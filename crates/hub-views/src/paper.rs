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
    is_secret: bool,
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
        Self { title: title.into(), body, has_title: true, is_turned: false, is_secret: false }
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

    /// Puts a picture where the text only names it, such as `![Boiler](boiler.jpg)`. `kind` is what it is written as.
    pub fn with_picture(self, name: &str, kind: &str, content: &[u8]) -> Self {
        let there = format!("src=\"data:{kind};base64,{}\"", BASE64_STANDARD.encode(content));
        Self { body: self.body.replace(&format!("src=\"{}\"", escaped(name)), &there), ..self }
    }

    /// A key or code that somebody keeps on paper, such as `ABCD-EFGH`. Every group gets a place of its own, so that nobody
    /// loses track while typing it. `about` says what it is for. [`Sheet::table`] and [`Sheet::steps`] add what else to
    /// know on the day somebody needs it.
    pub fn secret(title: impl Into<String>, about: &str, secret: &str) -> Self {
        let mut body = String::new();
        put(&mut body, "p", "about", about);
        body += "<div class=\"secret\">";
        for group in secret.split(|c: char| c == '-' || c.is_whitespace()).filter(|group| !group.is_empty()) {
            put(&mut body, "span", "group", group);
        }
        body += "</div>";
        Self { is_secret: true, ..Self::new(title, body) }
    }

    /// Adds names with their values, to be typed exactly as they are.
    pub fn table<'a>(mut self, heading: &str, rows: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let _ = write!(self.body, "<h2>{}</h2><table class=\"values\">", escaped(heading));
        for (name, value) in rows {
            let _ = write!(self.body, "<tr><th>{}</th><td>{}</td></tr>", escaped(name), escaped(value));
        }
        self.body += "</table>";
        self
    }

    /// Adds what to do, one after the other.
    pub fn steps<'a>(mut self, heading: &str, steps: impl IntoIterator<Item = &'a str>) -> Self {
        let _ = write!(self.body, "<h2>{}</h2><ol>", escaped(heading));
        for step in steps {
            let _ = write!(self.body, "<li>{}</li>", escaped(step));
        }
        self.body += "</ol>";
        self
    }

    /// Adds a line in small letters, such as when it was printed.
    pub fn note(mut self, words: &str) -> Self {
        put(&mut self.body, "p", "note", words);
        self
    }

    /// The file for the browser must not be there for longer than the browser needs it.
    pub fn is_secret(&self) -> bool {
        self.is_secret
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
p img{max-width:100%;max-height:110mm;border-radius:2mm}\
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
.place{color:#555}\
.about{max-width:160mm}.note{margin-top:7mm;font-size:9.5pt;color:#555}\
.secret,.values td{font-family:'Cascadia Mono',Consolas,'SF Mono',Menlo,'DejaVu Sans Mono',monospace}\
.secret{display:flex;flex-wrap:wrap;gap:3mm;max-width:173mm;margin:6mm 0}\
.group{width:22mm;padding:2.5mm 0;text-align:center;font-size:16pt;line-height:1.2;border:.3mm solid #888;border-radius:2mm}\
.values td{overflow-wrap:anywhere}.values th{font-weight:400;color:#555;white-space:nowrap}";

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
    fn a_secret_is_easy_to_type_from_paper() {
        let sheet = Sheet::secret("Recovery key", "Opens your backups.", "AB1C-D2EF 0G3H")
            .table("Backblaze B2", [("Bucket name", "our <home>")])
            .steps("If the hub breaks", ["Install it again.", "Enter the key."])
            .note("Printed today.");
        let page = sheet.page();
        assert!(sheet.is_secret() && !Sheet::plain("Letter", "Dear Kari").is_secret());
        assert_eq!(page.matches("<span class=\"group\">").count(), 3, "{page}");
        assert!(page.contains("<th>Bucket name</th><td>our &lt;home&gt;</td>"), "{page}");
        assert!(page.contains("<ol><li>Install it again.</li><li>Enter the key.</li></ol>"), "{page}");
    }

    #[test]
    fn a_picture_in_a_text_is_in_the_file() {
        let sheet = Sheet::markdown("Boiler", "It is old.\n\n![Boiler](boiler-1.jpg)");
        let page = sheet.with_picture("boiler-1.jpg", "image/jpeg", b"b").page();
        assert!(page.contains("<img src=\"data:image/jpeg;base64,Yg==\" alt=\"Boiler\""), "{page}");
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
