//! What goes on paper.
//!
//! It is a page for the browser of the computer, which has the printers, a preview and "Save as PDF" on every system. The
//! page asks for that by itself as soon as it is open. Nothing in it can load or run anything else.

use std::fmt::Write;

use base64::{Engine, prelude::BASE64_STANDARD};
use markdown::{CompileOptions, Options, ParseOptions};

use crate::files::text::with_line_ends;

/// One thing that somebody prints.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// What it is called, also as the name of a PDF.
    pub title: String,
    body: String,
    has_title: bool,
    is_turned: bool,
}

/// Something to look at on paper.
pub struct Picture {
    /// What it is written as, such as `image/jpeg`.
    pub kind: &'static str,
    pub content: Vec<u8>,
    /// It is wider than high, and so is its page.
    pub is_wide: bool,
}

impl Sheet {
    /// With its title above it.
    pub fn new(title: impl Into<String>, body: String) -> Self {
        Self { title: title.into(), body, has_title: true, is_turned: false }
    }

    /// A text that somebody or the AI has written, with everything that Markdown has.
    pub fn markdown(title: impl Into<String>, text: &str) -> Self {
        let options = Options {
            parse: ParseOptions::gfm(),
            // Whatever is written like a tag in there is only text, and links lead to websites and nowhere else.
            compile: CompileOptions { gfm_task_list_item_checkable: true, ..CompileOptions::gfm() },
        };
        // Only another language inside Markdown can fail.
        let body = markdown::to_html_with_options(&with_line_ends(text), &options).unwrap_or_default();
        Self { has_title: false, ..Self::new(title, body) }
    }

    /// With its title above everything else. A text that somebody has written goes on paper as it is: nobody wants “Letter
    /// to Kari” above “Dear Kari”.
    pub fn titled(self) -> Self {
        Self { has_title: true, ..self }
    }

    /// A text without any signs in it that mean something, such as code. Every line stays one.
    pub fn plain(title: impl Into<String>, text: &str) -> Self {
        Self { has_title: false, ..Self::new(title, format!("<pre>{}</pre>", escaped(text))) }
    }

    /// Each as large as the paper allows, on a page of its own.
    pub fn pictures(title: impl Into<String>, pictures: &[Picture]) -> Self {
        let mut body = String::new();
        for Picture { kind, content, is_wide } in pictures {
            let class = if *is_wide { "whole wide" } else { "whole" };
            let _ = write!(body, "<img class=\"{class}\" src=\"data:{kind};base64,");
            BASE64_STANDARD.encode_string(content, &mut body);
            body += "\" alt=\"\">";
        }
        Self { has_title: false, ..Self::new(title, body) }
    }

    /// Wider than high, and all of it on one page, in letters as large as that allows.
    pub fn turned(self) -> Self {
        Self { is_turned: true, ..self }
    }

    /// Everything in one file for a browser.
    pub fn page(&self) -> String {
        let title = escaped(&self.title);
        let (turned, class) = if self.is_turned { ("@page{size:landscape;margin:10mm}", "fits") } else { ("", "") };
        let heading = if self.has_title { format!("<h1>{title}</h1>") } else { String::new() };
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" \
             content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; script-src '{ASKS_HASH}'\">\
             <title>{title}</title><style>{LOOK}{turned}</style></head><body class=\"{class}\">{heading}{}<script>{ASKS}</script></body></html>",
            self.body
        )
    }
}

/// Makes the letters of a page that everything has to fit on as large as they can be, and opens the window with the
/// printers. The browser runs only what has this very hash.
const ASKS: &str = "addEventListener(\"load\",()=>{const b=document.body;\
for(let s=1.4;b.className;s-=.05){b.style.setProperty(\"--size\",s);\
if(s<.65||b.scrollHeight<=b.clientHeight)break}print()})";
const ASKS_HASH: &str = "sha256-4+VrDb7b2C3Ey/0RC8wnZxKtxK8zw46XDZZNOqh1ywk=";

const LOOK: &str = "\
/* A browser leaves out the date and the address of the page where there is something else, even if that is empty. */\
@page{margin:14mm;@top-left{content:''}@top-center{content:''}@top-right{content:''}\
@bottom-left{content:''}@bottom-center{content:''}@bottom-right{content:''}}\
*{box-sizing:border-box;print-color-adjust:exact;-webkit-print-color-adjust:exact}\
body{font:11pt/1.5 'Segoe UI Variable Text','Segoe UI',system-ui,sans-serif;color:#111;background:#fff;margin:0}\
@media screen{body{max-width:1000px;margin:32px auto;padding:0 24px}}\
h1{font-size:20pt;line-height:1.2;font-weight:600;margin:0 0 5mm}\
h2{font-size:14pt;margin:7mm 0 2mm}h3{font-size:12pt;margin:5mm 0 1mm}h1,h2,h3{break-after:avoid}\
p,ul,ol,table{margin:0 0 3mm}ul,ol{padding-left:6mm}li{break-inside:avoid}\
li>input{width:4mm;height:4mm;margin:0 2mm 0 0;vertical-align:-.6mm}li:has(>input){list-style:none;margin-left:-5mm}\
table{border-collapse:collapse}td,th{border:.2mm solid #bbb;padding:1.5mm 2.5mm;text-align:left;vertical-align:top}\
tr{break-inside:avoid}a{color:inherit}pre{white-space:pre-wrap;font-size:9.5pt}\
blockquote{margin:0 0 3mm;padding-left:4mm;border-left:.6mm solid #bbb;color:#444}\
@page wide{size:landscape;margin:8mm}.wide{page:wide}\
.whole{display:block;margin:auto;max-width:100%;max-height:97vh;object-fit:contain;break-after:page}\
.whole:last-of-type{break-after:auto}\
/* As much as A4 and Letter both have room for. */\
.fits{height:188mm}@media screen{.fits{width:259mm;max-width:none;padding:0}}.fits h1{margin-bottom:4mm}\
.days{width:calc(100% - .4mm);height:172mm;margin:0;table-layout:fixed}\
.days th{border:0;font-weight:600;font-size:9.5pt;color:#555;padding:0 0 1mm 1mm}\
.days td{padding:1mm;font-size:calc(8.5pt*var(--size,1));line-height:1.3}\
.days .out,.days .out *{color:#999}.days .out{background:#f6f6f6}.number{font-weight:600;font-size:1.2em;margin-bottom:.1em}\
.one{border-left:.9mm solid #888;padding-left:1.2mm;margin-bottom:.8mm;overflow-wrap:anywhere;break-inside:avoid}\
.time,.who{color:#555;font-variant-numeric:tabular-nums}\
.box{display:inline-block;width:.85em;height:.85em;margin-right:.4em;border:.25mm solid #555;border-radius:.2em;vertical-align:-.1em}\
.box.done{background:#555}s{color:#777}\
.list h2{border-bottom:.2mm solid #ccc;padding-bottom:1mm}\
.list .one{display:flex;gap:4mm;margin-bottom:2mm;padding-left:3mm}.list .time{flex:none;width:32mm}\
.place{color:#555}";

/// Words as they are, whatever is in them.
pub fn escaped(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    for letter in words.chars() {
        match letter {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\'' => out += "&#39;",
            _ => out.push(letter),
        }
    }
    out
}

/// Puts words between two tags with this class.
pub(crate) fn put(out: &mut String, tag: &str, class: &str, words: &str) {
    // Writing to a text cannot fail.
    let _ = write!(out, "<{tag} class=\"{class}\">{}</{tag}>", escaped(words));
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    #[test]
    fn a_list_goes_on_paper_with_its_boxes() {
        let list = Sheet::markdown("Packing list", "For the cabin\n\n- [x] Skis\n- [ ] Warm socks");
        let page = list.page();
        assert!(page.contains("<title>Packing list</title>") && !page.contains("<h1>"), "{page}");
        assert_eq!(page.matches("<input type=\"checkbox\"").count(), 2, "{page}");
        assert_eq!(page.matches("checked").count(), 1, "{page}");
        assert!(list.titled().page().contains("<h1>Packing list</h1><p>For the cabin</p>"));
    }

    #[test]
    fn every_photo_gets_its_own_page() {
        let photo = |is_wide| Picture { kind: "image/jpeg", content: vec![1, 2, 3], is_wide };
        let page = Sheet::pictures("Beach.jpg", &[photo(true), photo(false)]).page();
        assert!(page.contains("<img class=\"whole wide\" src=\"data:image/jpeg;base64,AQID\" alt=\"\">"), "{page}");
        assert!(page.contains("<title>Beach.jpg</title>") && !page.contains("<h1>"), "{page}");
        assert_eq!(page.matches("<img").count(), 2, "{page}");
    }

    #[test]
    fn nothing_in_a_text_runs() {
        let text = "<script>alert(1)</script> [a](javascript:alert) <img src=x onerror=alert(3)>";
        let page = Sheet::markdown("</title><script>alert(4)</script>", text).page();
        assert_eq!(page.matches("<script").count(), 1, "{page}");
        assert!(!page.contains("javascript:alert\"") && !page.contains("<img"), "{page}");
    }

    #[test]
    fn the_browser_knows_the_one_script() {
        let hash = BASE64_STANDARD.encode(Sha256::digest(ASKS));
        assert_eq!(ASKS_HASH, format!("sha256-{hash}"));
    }
}
