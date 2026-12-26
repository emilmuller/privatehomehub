//! What a page on the web says, as text, and which pictures are on it.

use std::{collections::HashSet, sync::LazyLock};

use hub_words::shortened;
use regex_lite::Regex;
use reqwest::{
    Url,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue},
};

use crate::{Internet, Problem};

/// What comes after that is left out.
const LARGEST: usize = 8 * 1024 * 1024;
/// Longer names are cut.
const LONGEST_TITLE: usize = 200;

static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<(meta|img)\b((?:[^>"']|"[^"]*"|'[^']*')*)>"#).expect("it is right"));
static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)([a-zA-Z-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#).expect("it is right"));

/// A page as it was when it was opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebPage {
    /// Where it was in the end, which can be another address than the one that was asked for.
    pub address: String,
    /// Empty if the page does not say what it is called.
    pub title: String,
    /// What there is to read on it, as Markdown.
    pub text: String,
    /// The addresses of the pictures on it. The one that stands for the page comes first, if it names one.
    pub pictures: Vec<String>,
}

impl Internet {
    /// Opens a page and reads it.
    pub async fn page(&self, address: &str) -> Result<WebPage, Problem> {
        let accept = HeaderValue::from_static("text/markdown, text/html;q=0.9, */*;q=0.8");
        let mut response = self.get(address, HeaderMap::from_iter([(ACCEPT, accept)])).await?;
        let (status, address) = (response.status(), response.url().to_string());
        let kind = response.headers().get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        let kind = kind.to_lowercase();
        let is_text = ["text/", "json", "xml", "javascript"].iter().any(|known| kind.contains(known));
        if !kind.is_empty() && !is_text {
            return Err(Problem::NoText(kind));
        }
        let mut body = Vec::new();
        while let Some(piece) = response.chunk().await.map_err(reqwest::Error::without_url)? {
            body.extend_from_slice(&piece);
            if body.len() > LARGEST {
                break;
            }
        }
        let text = String::from_utf8_lossy(&body).into_owned();
        let page = if kind.contains("html") || text.trim_start().starts_with("<!") {
            let at = address.clone();
            // Large pages take a while.
            let read = tokio::task::spawn_blocking(move || {
                let pictures = Url::parse(&at).map(|at| pictures_in(&text, &at)).unwrap_or_default();
                WebPage { pictures, ..from_html(&text) }
            });
            let read = read.await;
            read.map_err(|error| Problem::Unreachable(error.to_string()))?
        } else {
            WebPage { title: heading(&text), text, ..WebPage::default() }
        };
        let page = WebPage { address, ..page };
        if status.is_success() { Ok(page) } else { Err(Problem::Refused { status, says: page.text }) }
    }
}

fn from_html(html: &str) -> WebPage {
    let skip = vec!["script", "style", "noscript", "svg", "iframe", "template", "head"];
    let text = htmd::HtmlToMarkdown::builder().skip_tags(skip).build().convert(html).unwrap_or_default();
    let title = title_in(html).filter(|title| !title.is_empty()).unwrap_or_else(|| heading(&text));
    WebPage { title, text, ..WebPage::default() }
}

/// What stands in the tab of a browser.
fn title_in(html: &str) -> Option<String> {
    let at = html.as_bytes().windows(6).position(|some| some.eq_ignore_ascii_case(b"<title"))?;
    let (_, rest) = html[at..].split_once('>')?;
    // Pictures in the page may have titles as well, and those come later.
    let (title, _) = rest.split_once("</")?;
    let title = html_escape::decode_html_entities(title);
    Some(shortened(&title, LONGEST_TITLE))
}

/// Those that the page wants others to show for it, and then the ones that somebody sees on it.
fn pictures_in(html: &str, at: &Url) -> Vec<String> {
    let (mut named, mut seen) = (Vec::new(), Vec::new());
    for tag in TAG.captures_iter(html) {
        let attribute = |names: &[&str]| {
            let of = ATTRIBUTE
                .captures_iter(&tag[2])
                .find(|one| names.iter().any(|name| one[1].eq_ignore_ascii_case(name)))?;
            let value = of.get(2).or(of.get(3)).or(of.get(4))?.as_str();
            Some(html_escape::decode_html_entities(value.trim()).into_owned())
        };
        let (all, link) = if tag[1].eq_ignore_ascii_case("meta") {
            let is_picture = attribute(&["property", "name"]).is_some_and(|name| {
                ["og:image", "og:image:url", "og:image:secure_url", "twitter:image"]
                    .contains(&name.to_lowercase().as_str())
            });
            (&mut named, attribute(&["content"]).filter(|_| is_picture))
        } else {
            // Many pages only load a picture once somebody comes near it, and name it in the second one until then.
            let link = attribute(&["src"]).filter(|link| !link.is_empty() && !link.starts_with("data:"));
            (&mut seen, link.or_else(|| attribute(&["data-src"])))
        };
        let address = link.filter(|link| !link.is_empty()).and_then(|link| at.join(&link).ok());
        all.extend(address.filter(|address| matches!(address.scheme(), "http" | "https")).map(String::from));
    }
    let mut known = HashSet::new();
    named.into_iter().chain(seen).filter(|address| known.insert(address.clone())).collect()
}

fn heading(text: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(|title| shortened(title, LONGEST_TITLE))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_says_what_it_is_called() {
        let page = from_html(
            "<!doctype html><html><head><TITLE lang=en>\n Salt &amp; pepper </TITLE><style>p{}</style></head>
             <body><h1>Spices</h1><p>Keep them <b>dry</b>.</p></body></html>",
        );
        assert_eq!(page.title, "Salt & pepper");
        assert_eq!(page.text.trim(), "# Spices\n\nKeep them **dry**.");
        assert_eq!(from_html("<html><body><h1>Spices</h1></body></html>").title, "Spices");
        assert_eq!(from_html("<p>Nothing</p>").title, "");
    }

    #[test]
    fn a_page_says_which_pictures_are_on_it() {
        let page = r#"<head><meta name="author" content="x.png"><META content="/kari.jpg?w=1&amp;h=2" property="og:image"></head>
            <img alt="a > b" src='team/ola.png'><img src="data:image/gif;base64,AA" data-src="//cdn.example/per.webp">
            <img src="/kari.jpg?w=1&h=2"><img alt="nothing">"#;
        let at = Url::parse("https://clinic.example/people/").unwrap();
        assert_eq!(
            pictures_in(page, &at),
            [
                "https://clinic.example/kari.jpg?w=1&h=2",
                "https://clinic.example/people/team/ola.png",
                "https://cdn.example/per.webp",
            ]
        );
    }

    #[tokio::test]
    async fn devices_at_home_cannot_be_opened() {
        let internet = Internet::new(true).unwrap();
        for address in [
            "http://127.0.0.1/",
            "http://192.168.1.1/",
            "http://[::1]:8080/",
            "http://[::ffff:10.0.0.1]/",
            "http://100.100.1.1/",
            "http://169.254.169.254/latest",
            "http://0x7f.1/",
            "http://2130706433/",
            "http://localhost/",
        ] {
            let problem = internet.page(address).await.unwrap_err();
            assert!(problem.to_string().contains("public internet"), "{address}: {problem}");
        }
        assert!(matches!(internet.page("file:///etc/passwd").await, Err(Problem::NotTheWeb)));
    }
}
