//! What a page on the web says, as text.

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue};

use crate::{Internet, Problem};

/// What comes after that is left out.
const LARGEST: usize = 8 * 1024 * 1024;
/// Longer names are cut.
const LONGEST_TITLE: usize = 200;

/// A page as it was when it was opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebPage {
    /// Where it was in the end, which can be another address than the one that was asked for.
    pub address: String,
    /// Empty if the page does not say what it is called.
    pub title: String,
    /// What there is to read on it, as Markdown.
    pub text: String,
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
            // Large pages take a while.
            let read = tokio::task::spawn_blocking(move || from_html(&text)).await;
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
    Some(first_words(&title))
}

fn heading(text: &str) -> String {
    text.lines().find_map(|line| line.strip_prefix("# ")).map(first_words).unwrap_or_default()
}

fn first_words(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(LONGEST_TITLE) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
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
