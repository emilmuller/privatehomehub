//! What a mail looks like as its sender designed it, without anything in it that reaches out into the internet.
//!
//! Pictures from elsewhere tell the sender that somebody reads this, when and where. So a page only has numbers for them, the
//! hub gets them once ([`crate::pictures`]), and what was only put there to be noticed is left out.

use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};

use hub_internet::owner_of;
use regex_lite::{Captures, Regex};
use serde::{Deserialize, Serialize};

use crate::lock;

/// More than this is no page that anybody designed, in bytes.
const MOST: usize = 3_000_000;
/// More pictures than this are not in it.
const MOST_PICTURES: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Its pictures are `picture:0`, `picture:1` and so on.
    pub html: String,
    pub pictures: Vec<Picture>,
    /// What the pictures that came with the mail are, by [`Picture::id`].
    pub own: Vec<(String, Vec<u8>)>,
    /// Who would have been told that somebody reads this, by the names of their sites.
    pub trackers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// The same for the same picture in another mail.
    pub id: String,
    /// Where to get it, unless it came with the mail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Nobody nests elements this deep. Each level makes a parser slower, and browsers stop at 512.
const DEEPEST: usize = 2000;
/// How often a parser may repeat what nobody closed, such as a colour that has to go on in each new paragraph.
const MOST_REPEATED: usize = 1_000_000;
/// What a new one of its kind closes, or what cannot hold anything.
const NEVER_DEEP: &[&str] = &[
    "area", "base", "body", "br", "col", "colgroup", "dd", "dt", "embed", "head", "hr", "html", "img", "input", "li",
    "link", "meta", "option", "p", "param", "source", "tbody", "td", "tfoot", "th", "thead", "tr", "track", "wbr",
];
const GOES_ON: &[&str] =
    &["a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"];

/// Whether a page is there to keep the hub busy and not for people. A small mail can take hours otherwise. Look before
/// anything parses it.
pub fn is_trap(html: &str) -> bool {
    let mut open: HashMap<String, usize> = HashMap::new();
    let (mut depth, mut goes_on, mut repeated) = (0, 0, 0);
    for (at, _) in html.match_indices('<') {
        let rest = &html[at + 1..];
        let (closes, rest) = rest.strip_prefix('/').map_or((false, rest), |rest| (true, rest));
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
        if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let name = rest[..end.min(20)].to_ascii_lowercase();
        let lasts = GOES_ON.contains(&name.as_str());
        if NEVER_DEEP.contains(&name.as_str()) {
            repeated += goes_on;
        } else if !closes {
            repeated += goes_on;
            depth += 1;
            goes_on += usize::from(lasts);
            *open.entry(name).or_default() += 1;
        } else if let Some(count) = open.get_mut(&name).filter(|count| **count > 0) {
            *count -= 1;
            depth -= 1;
            goes_on -= usize::from(lasts);
        }
        if depth > DEEPEST || repeated > MOST_REPEATED {
            return true;
        }
    }
    false
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is right")
}

static BODY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)<(/?)body\b"));
static ITS_BODY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"<div((?:\s+[^\s="'>]+="[^"]*")*?) data-body=""((?:\s+[^\s="'>]+="[^"]*")*)>"#));
static CSS_ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)url\(\s*(?:"([^"]*)"|'([^']*)'|&quot;(.*?)&quot;|([^)"']*))\s*\)"#));
pub static STYLES: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)<style\b[^>]*>(.*?)</style>"));
pub static NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(="|url\()picture:(\d+)"#));
static IMG: LazyLock<Regex> = LazyLock::new(|| pattern(r#"<img(?:\s+[^\s="'>]+(?:="[^"]*")?)*\s*/?>"#));
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\s([^\s="'>]+)="([^"]*)""#));
static TINY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)(?:^|[;\s])(width|height)\s*:\s*0*([0-3])(?:px)?\s*(?:;|!|$)"));

/// What services that count readers call their pictures.
static COUNTS_READERS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?ix)
        /track(ing)?/(open|pixel|view) | /wf/open | /(email|mail|message|newsletter)s?[-_/]?opens?\b
        | /open\.(aspx|gif|php|png|jsp|ashx) | /(pixel|beacon|track(er|ing)?|1x1|o)\.(gif|png)(\?|$)
        | /e[23]t/[ot]/ | /__ptq\.gif | /__utm\.gif | /tr/op/ | /oo/ | /e/o/ | /on\.jsp | [?&]l=open\b
        | ^https?://(email|mg|mail)\.[^/]+/o/ | \.awstrack\.me/ | ^https?://(track|trk|pixel|beacon|opens)\.
        | google-analytics\.com/ | doubleclick\.net/ | facebook\.com/tr\b | linkedin\.com/emimp | emltrk\.com/
        | mailtrack\.io/ | mailfoogae\.appspot\.com/ | yesware\.com/ | getnotify\.com/ | bl-1\.com/ | mailstat\.us/
        | r\.superhuman\.com/ | mixmax\.com/api/ | via\.intercom\.io/o | pstmrk\.it/open | mjt\.lu/oo
        | list-manage\.com/track",
    )
});

/// Parts of an address that only say who came from where.
const MARKS: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "ttclid",
    "twclid",
    "igshid",
    "mc_eid",
    "mc_cid",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "hsctatracking",
    "mkt_tok",
    "oly_enc_id",
    "oly_anon_id",
    "vero_id",
    "vero_conv",
    "wickedid",
    "rb_clickid",
    "ml_subscriber",
    "ml_subscriber_hash",
    "_ke",
    "_kx",
    "_openstat",
    "irclickid",
    "s_cid",
    "ck_subscriber_id",
    "bsft_eid",
    "bsft_uid",
    "dm_i",
    "ef_id",
    "epik",
];

/// An address that does not say who follows it, as far as anybody can tell from outside.
pub fn without_marks(address: &str) -> Cow<'_, str> {
    let (rest, place) = address.split_at(address.find('#').unwrap_or(address.len()));
    let Some((page, asks)) = rest.split_once('?') else { return address.into() };
    let is_mark = |ask: &&str| {
        let name = ask.split('=').next().unwrap_or_default().to_ascii_lowercase();
        name.starts_with("utm_") || MARKS.contains(&name.as_str())
    };
    if !asks.split('&').any(|ask| is_mark(&ask)) {
        return address.into();
    }
    let kept = asks.split('&').filter(|ask| !is_mark(ask)).collect::<Vec<_>>().join("&");
    let ask = if kept.is_empty() { "" } else { "?" };
    format!("{page}{ask}{kept}{place}").into()
}

/// Gives each picture its number.
struct Pictures {
    /// What came with the mail, by the name that the page has for it.
    came_along: Vec<(String, Vec<u8>)>,
    found: Mutex<(Vec<Picture>, Vec<(String, Vec<u8>)>)>,
}

impl Pictures {
    fn number(&self, id: String, from: Option<&str>, content: Option<&[u8]>) -> Option<usize> {
        let (pictures, own) = &mut *lock(&self.found);
        if let Some(at) = pictures.iter().position(|picture| picture.id == id) {
            return Some(at);
        }
        if pictures.len() >= MOST_PICTURES {
            return None;
        }
        own.extend(content.map(|content| (id.clone(), content.to_vec())));
        pictures.push(Picture { id, from: from.map(str::to_owned) });
        Some(pictures.len() - 1)
    }

    fn place(&self, address: &str) -> Option<String> {
        let address = address.trim();
        let id = |of: &[u8]| blake3::hash(of).to_hex()[..32].to_owned();
        let content = |content: &[u8]| self.number(id(content), None, Some(content));
        let scheme = address.split(':').next().unwrap_or_default().to_ascii_lowercase();
        let number = match scheme.as_str() {
            "cid" => {
                let name = address[4..].trim_matches(['<', '>']);
                let is_it = |known: &str| known == name || known == name.replace("%40", "@");
                content(&self.came_along.iter().find(|(known, _)| is_it(known))?.1)?
            }
            "data" => {
                let (kind, data) = address[5..].split_once(',')?;
                let kind = kind.to_ascii_lowercase();
                if !kind.starts_with("image/") || kind.contains("svg") || !kind.ends_with(";base64") {
                    return None;
                }
                let data: String = data.split_whitespace().collect::<String>().replace("%3D", "=");
                content(&data_encoding::BASE64.decode(data.as_bytes()).ok()?)?
            }
            "http" | "https" => self.number(id(address.as_bytes()), Some(address), None)?,
            _ => return None,
        };
        Some(format!("picture:{number}"))
    }

    /// A style with numbers for its pictures.
    fn style<'s>(&self, css: &'s str) -> Cow<'s, str> {
        CSS_ADDRESS.replace_all(css, |found: &Captures<'_>| {
            let address = (1..=4).find_map(|at| found.get(at)).map_or("", |address| address.as_str());
            self.place(address).map_or_else(|| "none".into(), |place| format!("url({place})"))
        })
    }
}

/// Whether somebody who reads this would not see the picture.
fn is_hidden(img: &str) -> bool {
    let of = |name: &str| ATTRIBUTE.captures_iter(img).find(|found| found[1].eq_ignore_ascii_case(name));
    let value = |name: &str| of(name).map(|found| found[2].to_owned());
    let style = value("style").unwrap_or_default().to_ascii_lowercase();
    let in_style = |name: &str| TINY.captures_iter(&style).any(|found| &found[1] == name);
    let size = |name: &str| {
        let said = value(name).and_then(|size| size.trim().trim_end_matches("px").parse::<f32>().ok());
        if in_style(name) { Some(1.) } else { said }
    };
    // What is only one of these holds other things apart.
    match (size("width"), size("height")) {
        (Some(width), Some(height)) => width <= 3. && height <= 3.,
        (Some(one), None) | (None, Some(one)) => one <= 3.,
        (None, None) => {
            let style: String = style.split_whitespace().collect();
            ["display:none", "visibility:hidden", "opacity:0;"].iter().any(|hides| style.contains(hides))
                && value("class").is_none()
        }
    }
}

impl Page {
    /// `came_along` has the pictures in the mail, by the names that the page has for them.
    pub fn new(html: &str, came_along: Vec<(String, Vec<u8>)>) -> Option<Self> {
        if html.len() > MOST || is_trap(html) {
            return None;
        }
        // The cleaner takes this away, and all of its colours with it. So it gets another name until it is through.
        let html =
            BODY.replace_all(html, |found: &Captures<'_>| if found[1].is_empty() { "<div data-body" } else { "</div" });
        let pictures = Arc::new(Pictures { came_along, found: Default::default() });
        let numbers = pictures.clone();
        let mut cleaner = ammonia::Builder::default();
        cleaner
            .rm_clean_content_tags(["style"])
            .add_clean_content_tags(["title", "xml"])
            .add_tags(["style", "font", "center"])
            .add_generic_attributes([
                "style",
                "class",
                "id",
                "align",
                "valign",
                "width",
                "height",
                "bgcolor",
                "background",
                "color",
                "face",
                "size",
                "border",
                "cellpadding",
                "cellspacing",
                "dir",
                "data-body",
            ])
            .add_url_schemes(["data", "cid"])
            .url_relative(ammonia::UrlRelative::Deny)
            .link_rel(None)
            .attribute_filter(move |_, attribute, value| match attribute {
                "style" => Some(numbers.style(value)),
                "src" | "background" => numbers.place(value).map(Cow::Owned),
                "href" if value.starts_with("data:") || value.starts_with("cid:") => None,
                "href" => Some(without_marks(value)),
                _ => Some(value.into()),
            });
        let html = cleaner.clean(&html).to_string();
        let html = ITS_BODY.replacen(&html, 1, "<body$1$2>");
        let html = STYLES
            .replace_all(&html, |found: &Captures<'_>| found[0].replacen(&found[1], &pictures.style(&found[1]), 1));
        let (found_pictures, mut own) = std::mem::take(&mut *lock(&pictures.found));

        let mut trackers: Vec<String> = vec![];
        let html = IMG.replace_all(&html, |found: &Captures<'_>| {
            let img = &found[0];
            let number = ATTRIBUTE.captures_iter(img).find(|found| &found[1] == "src");
            let number = number.and_then(|found| found[2].strip_prefix("picture:")?.parse::<usize>().ok());
            let from = number.and_then(|number| found_pictures.get(number)?.from.as_deref());
            match from.filter(|from| is_hidden(img) || COUNTS_READERS.is_match(from)) {
                Some(from) => {
                    trackers.extend(owner_of(from).filter(|owner| !trackers.contains(owner)));
                    String::new()
                }
                None => img.to_owned(),
            }
        });
        // Only what is still in it counts. The hub gets all of these, and must not ask for what counts readers.
        let mut pictures: Vec<Picture> = vec![];
        let html = NUMBER.replace_all(&html, |found: &Captures<'_>| {
            let Some(picture) = found[2].parse::<usize>().ok().and_then(|number| found_pictures.get(number)) else {
                return found[1].to_owned();
            };
            let number = pictures.iter().position(|known| known.id == picture.id).unwrap_or_else(|| {
                pictures.push(picture.clone());
                pictures.len() - 1
            });
            format!("{}picture:{number}", &found[1])
        });
        own.retain(|(id, _)| pictures.iter().any(|picture| picture.id == *id));
        Some(Self { html: html.into_owned(), pictures, own, trackers })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(html: &str) -> Page {
        Page::new(html, vec![("logo@shop".into(), b"png".to_vec())]).unwrap()
    }

    #[test]
    fn a_page_reaches_nowhere() {
        let page = page(
            "<html><head><title>Sale</title><meta http-equiv=refresh content='0;url=https://spy.example'><base href='https://spy.example'>
             <style>@import url('https://spy.example/a.css'); .hero { background: url( \"https://shop.example/hero.jpg\" ) }</style></head>
             <body bgcolor=red onload='x()'><script>x()</script><link rel=stylesheet href='https://spy.example/b.css'>
             <table background='https://shop.example/hero.jpg'><tr><td style='color:red; background:url(https://shop.example/b.png)'>
             <img src='cid:logo@shop' alt=Logo onerror='x()'><img src='https://shop.example/hero.jpg' srcset='https://spy.example/2x.jpg 2x'>
             <a href='https://shop.example/sale?id=4&utm_source=mail&mc_eid=99#top'>Shop</a><a href='javascript:x()'>No</a>
             <iframe src='https://spy.example'></iframe><form action='https://spy.example'><input name=password></form></table></body></html>",
        );
        let html = &page.html;
        for bad in ["spy", "x()", "refresh", "https://shop.example/hero", "Sale<", "<form", "<input", "mc_eid", "utm"] {
            assert!(!html.contains(bad), "{bad} in {html}");
        }
        assert!(
            html.contains("<body bgcolor=\"red\"") && html.contains("color:red; background:url(picture:"),
            "{html}"
        );
        assert!(html.contains("https://shop.example/sale?id=4#top"), "{html}");
        // The same picture has the same number, and the one that is there already needs no address.
        let from: Vec<_> = page.pictures.iter().map(|picture| picture.from.as_deref()).collect();
        assert_eq!(from.iter().filter(|from| **from == Some("https://shop.example/hero.jpg")).count(), 1);
        assert_eq!((page.own.len(), from.iter().filter(|from| from.is_none()).count()), (1, 1));
    }

    #[test]
    fn what_only_counts_readers_is_left_out() {
        let page = page(
            "<p>Your picture:7</p><img src='https://shop.example/logo.png' width=120 height=40>
             <img src='https://shop.example/line.gif' width=600 height=1>
             <img src='https://a.list-manage.com/track/open.php?u=1' width=1 height=1><img src='https://news.club.co.uk/x' height='1px'>
             <img src='https://one.example/a.png' style='width: 1px; height:1px !important'><img src='https://two.example/wf/open?upn=3'>",
        );
        assert_eq!(page.trackers, ["list-manage.com", "club.co.uk", "one.example", "two.example"]);
        assert_eq!(page.html.matches("<img").count(), 2, "{}", page.html);
        assert!(page.html.contains("Your picture:7"));
        // The hub does not ask for them either.
        let from: Vec<_> = page.pictures.iter().filter_map(|picture| picture.from.as_deref()).collect();
        assert_eq!(from, ["https://shop.example/logo.png", "https://shop.example/line.gif"]);
    }

    #[test]
    fn what_only_keeps_the_hub_busy_is_no_page() {
        let colors: String = (0..1500).map(|number| format!("<font color=\"#{number}\">")).collect();
        for trap in [
            "<div>".repeat(100_000),
            "<DIV></b><x-y>".repeat(5000),
            "<table><tr><td>".repeat(5000),
            format!("{colors}{}", "<p>Hello".repeat(1000)),
        ] {
            assert!(is_trap(&trap) && Page::new(&trap, vec![]).is_none(), "{}", &trap[..50]);
        }
        // Not everybody closes everything.
        let long = "<tr><td><p>One<br><b>two</b><img src=x><li>three < four".repeat(20_000);
        assert!(!is_trap(&format!("<html><body><font size=2><table>{long}</table>")));
        assert!(!is_trap(&format!("{}Hello", "<div><blockquote>".repeat(400))));
    }

    #[test]
    fn addresses_lose_what_only_says_who_follows_them() {
        assert_eq!(without_marks("https://a.example/?utm_medium=x&fbclid=2"), "https://a.example/");
        assert_eq!(without_marks("https://a.example/?q=1&b#utm_x=1"), "https://a.example/?q=1&b#utm_x=1");
    }
}
