//! Where a website has its logo, as browsers and phones look for it.

use std::sync::LazyLock;

use hub_internet::reqwest::Url;
use regex_lite::Regex;
use serde::Deserialize;

/// A picture that a website offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub address: String,
    kind: Kind,
    /// Its width in pixels, as far as the page says so.
    size: u32,
}

/// What it is there for, the best one first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// For the home screen of a phone: square, large, and without anything see-through.
    Phone,
    /// The same, for a website that somebody installs.
    App,
    /// For the tab of a browser, in lines that are sharp at any size.
    Drawing,
    /// For the tab of a browser.
    Tab,
    /// Where these have always been. The page does not say that there is one.
    Usual,
}

static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<link\b((?:[^>"']|"[^"]*"|'[^']*')*)>"#).expect("it is right"));
static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)([a-zA-Z-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#).expect("it is right"));

/// The parts of each `<link>` that count: what it is, where it leads, its sizes, and the kind of file.
fn tags(page: &str) -> impl Iterator<Item = [String; 4]> + '_ {
    TAG.captures_iter(page).map(|tag| {
        let mut parts = <[String; 4]>::default();
        for attribute in ATTRIBUTE.captures_iter(&tag[1]) {
            let at = ["rel", "href", "sizes", "type"].iter().position(|name| attribute[1].eq_ignore_ascii_case(name));
            let value = attribute.get(2).or(attribute.get(3)).or(attribute.get(4)).map_or("", |value| value.as_str());
            if let Some(at) = at.filter(|at| parts[*at].is_empty()) {
                parts[at] = html_escape::decode_html_entities(value.trim()).into_owned();
            }
        }
        parts
    })
}

/// An address on the web. Pictures that are written into the page itself are too small to matter.
fn address(at: &Url, link: &str) -> Option<String> {
    let address = at.join(link).ok().filter(|_| !link.is_empty())?;
    matches!(address.scheme(), "http" | "https").then(|| address.to_string())
}

/// The largest one of sizes such as `32x32 192x192`.
fn largest(sizes: &str) -> u32 {
    let width = |size: &str| size.to_lowercase().split_once('x')?.0.parse().ok();
    sizes.split_whitespace().filter_map(width).max().unwrap_or(0)
}

fn is_drawing(kind: &str, address: &str) -> bool {
    kind.contains("svg") || address.split(['?', '#']).next().is_some_and(|path| path.to_lowercase().ends_with(".svg"))
}

/// Those that a page names.
pub fn links(page: &str, at: &Url) -> Vec<Link> {
    let link = |[rel, href, sizes, kind]: [String; 4]| {
        let rel = rel.to_lowercase();
        let mut words = rel.split_whitespace();
        let address = address(at, &href)?;
        let kind = match () {
            () if rel.contains("apple-touch-icon") => Kind::Phone,
            // Only a shape, in whatever color the browser likes.
            () if rel.contains("mask-icon") || !words.any(|word| word == "icon") => return None,
            () if is_drawing(&kind, &address) => Kind::Drawing,
            () => Kind::Tab,
        };
        Some(Link { address, kind, size: largest(&sizes) })
    };
    tags(page).filter_map(link).collect()
}

/// Where the page says what it is like once somebody installs it.
pub fn manifest(page: &str, at: &Url) -> Option<Url> {
    let [_, href, ..] = tags(page).find(|[rel, ..]| rel.eq_ignore_ascii_case("manifest"))?;
    address(at, &href)?.parse().ok()
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    icons: Vec<Icon>,
}

#[derive(Deserialize)]
struct Icon {
    src: String,
    #[serde(default)]
    sizes: String,
    #[serde(default)]
    purpose: String,
}

pub fn in_manifest(manifest: &[u8], at: &Url) -> Vec<Link> {
    let icons = serde_json::from_slice::<Manifest>(manifest).map(|manifest| manifest.icons).unwrap_or_default();
    let icons = icons.into_iter().filter(|icon| !icon.purpose.contains("monochrome"));
    icons
        .filter_map(|icon| Some(Link { address: address(at, &icon.src)?, kind: Kind::App, size: largest(&icon.sizes) }))
        .collect()
}

pub fn usual(at: &Url) -> Vec<Link> {
    let all = ["/apple-touch-icon.png", "/favicon.ico"].into_iter().filter_map(|path| address(at, path));
    all.map(|address| Link { address, kind: Kind::Usual, size: 0 }).collect()
}

/// Each address once, in the order in which to try them.
pub fn best_first(mut links: Vec<Link>) -> Vec<String> {
    links.sort_by_key(|link| (link.kind, std::cmp::Reverse(link.size)));
    let mut all: Vec<String> = Vec::new();
    for link in links {
        if !all.contains(&link.address) {
            all.push(link.address);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_for_phones_comes_first() {
        let page = r#"<!doctype html><head><LINK rel="shortcut icon" href=/small.ico>
            <link rel="icon" type="image/svg+xml" href="/logo.svg?v=1&amp;x=2"><link rel="mask-icon" href="/mask.svg">
            <link rel='icon' sizes="32x32" href='//cdn.example/32.png'><link href="big.png" sizes="16x16 192x192" rel="icon">
            <link rel="stylesheet" href="/icon.css"><link rel="icon" href="data:image/png;base64,AAAA">
            <link rel="apple-touch-icon" sizes="120x120" href="/120.png"><link rel="apple-touch-icon-precomposed"
            sizes="180x180" href="/180.png"><link rel="manifest" href="/site.webmanifest">"#;
        let at: Url = "https://shop.example/no/".parse().unwrap();
        let manifest = br#"{ "icons": [{ "src": "a-512.png", "sizes": "512x512" }, { "src": "m.png", "purpose": "monochrome" }] }"#;
        let mut all = links(page, &at);
        all.extend(in_manifest(manifest, &super::manifest(page, &at).unwrap()));
        assert_eq!(
            best_first(all),
            [
                "https://shop.example/180.png",
                "https://shop.example/120.png",
                "https://shop.example/a-512.png",
                "https://shop.example/logo.svg?v=1&x=2",
                "https://shop.example/no/big.png",
                "https://cdn.example/32.png",
                "https://shop.example/small.ico",
            ]
        );
        assert_eq!(usual(&at).len(), 2);
    }
}
