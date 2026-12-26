//! Reads what somebody began to write in another program, so that they can go on with it here.
//!
//! What comes out is text the way the hub lets people write it (`hub_format`), and not as it is for reading: the lines end
//! where they ended there, and below it is no signature that the hub adds by itself, nor the mail it answers.

use std::sync::LazyLock;

use htmd::{HtmlToMarkdown, node::Node};
use mail_parser::MessageParser;
use regex_lite::Regex;

use crate::{
    content::{self, Content},
    earlier::{Step, repeated, steps},
    text::{beginning, introduces, is_hidden_by, quotes_at_the_end, without_introduction},
};

/// Something to go on with.
#[derive(Debug, Clone)]
pub struct Typed {
    /// Who it goes to, what it is about, and what it answers.
    pub about: Content,
    pub hidden: Vec<hub_protocol::mail::Party>,
    /// What somebody wrote, without what it repeats.
    pub own: String,
    /// The mail below that, as far as it repeats one.
    pub repeated: String,
    /// All of it as that program made it. None if it is only words.
    pub page: Option<String>,
    /// It has colours, pictures between the words or something else that this hub cannot write.
    pub is_styled: bool,
    pub files: Vec<File>,
}

#[derive(Debug, Clone)]
pub struct File {
    pub name: String,
    pub mime: String,
    /// What the page calls it, if it shows it.
    pub cid: Option<String>,
    /// Only the mail that it repeats shows it.
    pub is_below: bool,
    pub content: Vec<u8>,
}

/// `None` if nobody can read it.
pub fn read(raw: &[u8]) -> Option<Typed> {
    let about = content::read(raw)?;
    let mail = MessageParser::default().parse(raw)?;
    let page = content::html(&mail, "\n");
    let whole = page.as_deref().and_then(from_page);
    let Whole { own, repeated, is_styled, below } = whole.unwrap_or_else(|| {
        let (own, repeated) = from_plain(&mail.text_bodies().collect::<Vec<_>>().join("\n\n"));
        Whole { own, repeated, ..Whole::default() }
    });
    let shown = page.as_deref().map(content::shown).unwrap_or_default();
    let files = content::attached(&mail).into_iter().enumerate();
    let files = files.filter(|(_, part)| !content::is_for_programs(part)).map(|(index, part)| {
        let mime = content::mime_of(&part);
        let cid = part.content_id().map(|id| id.trim_matches(['<', '>']).to_owned());
        let cid = cid.filter(|cid| content::is_in_page(&mime, Some(cid), &shown));
        File {
            name: content::name_of(&part, index),
            is_below: cid.as_ref().is_some_and(|cid| below.contains(cid)),
            cid,
            mime,
            content: part.nested().map_or_else(|| part.decoded().into_owned(), |nested| nested.raw().to_vec()),
        }
    });
    let hidden = content::parties(mail.bcc());
    Some(Typed { about, hidden, own, repeated, page, is_styled, files: files.collect() })
}

/// What somebody wrote above the signature that the hub puts there. `None` if it does not end with that. Programs do not
/// agree about empty lines, so these do not count.
pub fn without_signature(own: &str, signature_page: &str) -> Option<String> {
    let signature = from_page(signature_page)?.own;
    let mut own: Vec<&str> = own.lines().collect();
    for wanted in signature.lines().rev().map(str::trim).filter(|line| !line.is_empty()) {
        while own.last().is_some_and(|line| line.trim().is_empty()) {
            own.pop();
        }
        own.pop().filter(|line| line.trim() == wanted)?;
    }
    Some(own.join("\n").trim_end().to_owned())
}

/// Whether something only repeats a mail, and nobody wrote between its lines or took anything out of it. Then the hub can
/// put the mail below by itself.
///
/// `known` is all that this mail says, and what it repeats itself.
pub fn repeats(repeated: &str, body: &str, known: &str) -> bool {
    let bare =
        |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() };
    let read = |line: &str| bare(&beginning(line, usize::MAX));
    let known: String =
        body.lines().chain(known.lines()).map(|line| line.trim_start_matches(['>', ' '])).map(read).collect();
    let there: Vec<&str> = repeated.lines().map(|line| line.trim_start_matches(['>', ' '])).collect();
    let all: String = there.iter().map(|line| read(line)).collect();
    // Who wrote it, when, and to whom stands above it.
    let is_head =
        |at: usize, line: &str| at < 8 && (introduces(line) || line.contains([':', '@']) || line.starts_with('-'));
    let is_all_known =
        there.iter().enumerate().all(|(at, line)| is_head(at, line.trim()) || known.contains(&read(line)));
    is_all_known && body.lines().all(|line| all.contains(&read(line)))
}

/// All of a page as text.
pub fn whole(page: &str) -> String {
    let Whole { own, repeated, .. } = from_page(page).unwrap_or_default();
    [own, repeated].join("\n\n").trim().to_owned()
}

fn from_plain(text: &str) -> (String, String) {
    let text = text.replace("\r\n", "\n");
    let text = text.trim();
    match quotes_at_the_end(text) {
        Some(at) => (without_introduction(&text[..at]).trim().to_owned(), text[at..].trim().to_owned()),
        None => (text.to_owned(), String::new()),
    }
}

/// A page as text.
#[derive(Default)]
struct Whole {
    /// What somebody wrote on it, and what it repeats below that.
    own: String,
    repeated: String,
    /// Something of how it looks gets lost.
    is_styled: bool,
    /// The names of the pictures that are only in what it repeats.
    below: Vec<String>,
}

/// The names of the pictures there, of those that came with the mail.
fn pictures(steps: &[Step<'_>]) -> Vec<String> {
    let places = steps.iter().filter(|step| !step.is_end).flat_map(|step| {
        ["src", "background", "style"].map(|name| step.node.attr(name).map(|value| format!("\"{value}\"")))
    });
    places.flatten().flat_map(|place| content::shown(&place)).collect()
}

fn from_page(html: &str) -> Option<Whole> {
    let tree = HtmlToMarkdown::new().html_to_tree(html).ok()?;
    let steps = steps(tree.root());
    let (from, to) = repeated(&steps).unwrap_or((steps.len(), steps.len()));
    let mut own = Writer::default();
    own.write(&steps, 0, from.min(steps.len()));
    let mut below = Writer::default();
    below.write(&steps, from, to.min(steps.len()));
    own.write(&steps, to, steps.len());
    let mut only_below = pictures(&steps[from.min(to)..to]);
    let elsewhere = [pictures(&steps[..from]), pictures(&steps[to..])].concat();
    only_below.retain(|name| !elsewhere.contains(name));
    Some(Whole { own: own.done(), repeated: below.done(), is_styled: own.is_styled, below: only_below })
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Look {
    bold: bool,
    italic: bool,
    struck: bool,
    link: Option<String>,
}

/// A few words that look the same.
#[derive(Debug, Clone)]
struct Run {
    text: String,
    look: Look,
}

/// Puts a page into lines the way a browser does.
#[derive(Default)]
struct Writer {
    lines: Vec<String>,
    line: Vec<Run>,
    /// Begins the next line, such as `- `.
    sign: String,
    /// There is an empty line before the next one.
    gap: bool,
    /// How many quotes it is in, and the line above.
    quotes: usize,
    quotes_above: usize,
    /// The lists it is in, with the number of the next line for those that count.
    lists: Vec<Option<u32>>,
    is_styled: bool,
}

const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "center",
    "dd",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tr",
    "ul",
];
const LEFT_OUT: &[&str] =
    &["head", "title", "style", "script", "noscript", "template", "svg", "object", "video", "audio"];

static STYLES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[;\s])(color|background(-color)?|font-family|font-size|text-align)\s*:")
        .expect("the pattern is right")
});

fn attribute(node: &Node<'_>, name: &str) -> String {
    node.attr(name).map(|value| value.to_string()).unwrap_or_default()
}

/// Whether there is a line above and below it that nobody typed.
fn has_room(name: &str) -> bool {
    matches!(name, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

impl Writer {
    fn write(&mut self, steps: &[Step<'_>], from: usize, to: usize) {
        let mut looks = vec![Look::default()];
        let mut at = from;
        while at < to {
            let step = &steps[at];
            at += 1;
            let Some(name) = step.node.tag_name() else {
                if !step.is_end
                    && let Some(text) = step.node.text()
                {
                    self.say(&text, looks.last().expect("there is always one"));
                }
                continue;
            };
            // Of something that is only here in part, only one of these comes.
            if step.is_end {
                looks.truncate(looks.len().saturating_sub(1).max(1));
                self.leave(name);
                continue;
            }
            if LEFT_OUT.contains(&name) || is_hidden_by(&attribute(&step.node, "style")) {
                at = step.end + 1;
                continue;
            }
            let look = self.look_of(name, &step.node, looks.last().expect("there is always one"));
            looks.push(look);
            self.enter(name, &step.node);
        }
        self.end_line();
    }

    fn look_of(&mut self, name: &str, node: &Node<'_>, around: &Look) -> Look {
        let mut look = around.clone();
        let style: String = attribute(node, "style").to_lowercase();
        let tight: String = style.split_whitespace().collect();
        let has = |all: &[&str]| all.iter().any(|one| tight.contains(one));
        look.bold |= matches!(name, "b" | "strong" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th")
            || has(&["font-weight:bold", "font-weight:6", "font-weight:7", "font-weight:8"]);
        look.bold &= !has(&["font-weight:normal", "font-weight:400"]);
        look.italic |= matches!(name, "i" | "em") || has(&["font-style:italic"]);
        look.struck |= matches!(name, "s" | "strike" | "del") || has(&["line-through"]);
        if name == "a" {
            let address = attribute(node, "href").trim().replace([' ', '\n', '\t'], "");
            let is_page = ["https://", "http://", "mailto:", "tel:"].iter().any(|kind| address.starts_with(kind));
            look.link = (is_page && !address.contains(')')).then_some(address);
        }
        self.is_styled |= matches!(name, "table" | "font" | "u" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "hr")
            || name != "body" && STYLES.is_match(&style);
        look
    }

    fn enter(&mut self, name: &str, node: &Node<'_>) {
        match name {
            "br" => {
                self.push_line();
                return;
            }
            "img" => {
                // Some programs draw these, and say in words which one it is.
                let says = attribute(node, "alt");
                let is_emoji = !says.is_empty() && says.chars().count() < 12 && !says.contains(char::is_alphanumeric);
                match is_emoji && says.chars().any(|c| !c.is_ascii()) {
                    true => self.say(&says, &Look::default()),
                    false => self.is_styled = true,
                }
                return;
            }
            "td" | "th" => return self.say(" ", &Look::default()),
            _ if !BLOCKS.contains(&name) => return,
            _ => {}
        }
        self.end_line();
        match name {
            _ if has_room(name) => self.gap |= !self.lines.is_empty() && self.lists.is_empty() && self.sign.is_empty(),
            "blockquote" => self.quotes += 1,
            "ul" => self.lists.push(None),
            "ol" => self.lists.push(Some(attribute(node, "start").parse().unwrap_or(1))),
            "li" => {
                let depth = self.lists.len().saturating_sub(1);
                let sign = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}. ", *number - 1)
                    }
                    _ => "- ".into(),
                };
                self.sign = "  ".repeat(depth) + &sign;
            }
            "hr" => {
                self.lines.push("---".into());
                self.gap = false;
            }
            _ => {}
        }
        if matches!(name, "ul" | "ol") {
            // Lists stand close to what is above and below them.
            self.gap = false;
        }
    }

    fn leave(&mut self, name: &str) {
        if !BLOCKS.contains(&name) {
            return;
        }
        self.end_line();
        match name {
            "blockquote" => self.quotes = self.quotes.saturating_sub(1),
            "ul" | "ol" => {
                self.lists.pop();
                self.gap = false;
            }
            "li" => self.sign.clear(),
            _ => self.gap |= has_room(name) && self.lists.is_empty() && !self.lines.is_empty(),
        }
    }

    /// Spaces and lines in a page only separate words.
    fn say(&mut self, text: &str, look: &Look) {
        let mut words = String::with_capacity(text.len());
        let ends_with_space = |line: &[Run]| line.last().is_none_or(|run| run.text.ends_with(' '));
        for c in text.chars() {
            match c {
                '\u{200b}' | '\u{feff}' | '\0' => {}
                _ if c.is_whitespace() => {
                    if !words.ends_with(' ') && !(words.is_empty() && ends_with_space(&self.line)) {
                        words.push(' ');
                    }
                }
                _ => words.push(c),
            }
        }
        if words.is_empty() {
            return;
        }
        match self.line.last_mut().filter(|run| run.look == *look) {
            Some(run) => run.text += &words,
            None => self.line.push(Run { text: words, look: look.clone() }),
        }
    }

    /// Something else begins. A line without words is only there if somebody made it.
    fn end_line(&mut self) {
        if self.line.iter().any(|run| !run.text.trim().is_empty()) {
            self.push_line();
        }
        self.line.clear();
    }

    fn push_line(&mut self) {
        let words = std::mem::take(&mut self.line).into_iter().map(written).collect::<String>();
        let quote = "> ".repeat(self.quotes);
        if std::mem::take(&mut self.gap)
            && self.lines.last().is_some_and(|last| !last.trim_matches(['>', ' ']).is_empty())
        {
            self.lines.push("> ".repeat(self.quotes.min(self.quotes_above)).trim_end().to_owned());
        }
        self.quotes_above = self.quotes;
        let line = format!("{quote}{}{}", std::mem::take(&mut self.sign), words.trim());
        self.lines.push(line.trim_end().to_owned());
    }

    fn done(&mut self) -> String {
        std::mem::take(&mut self.lines).join("\n").trim().to_owned()
    }
}

/// A few words with the signs that say how they look. The spaces around them stay outside, or they would be no signs.
fn written(run: Run) -> String {
    let Run { text, look } = run;
    let words = text.trim();
    if words.is_empty() {
        return text;
    }
    let (before, after) = (text.starts_with(' '), text.ends_with(' '));
    let mut out = match &look.link {
        Some(address) if !is_the_address(words, address) => format!("[{}]({address})", words.replace([']', '['], "")),
        _ => words.to_owned(),
    };
    for (is_on, sign) in [(look.struck, "~~"), (look.italic, "_"), (look.bold, "**")] {
        if is_on {
            out = format!("{sign}{out}{sign}");
        }
    }
    format!("{}{out}{}", if before { " " } else { "" }, if after { " " } else { "" })
}

/// Whether a link says where it goes, so that it is one without any signs.
fn is_the_address(words: &str, address: &str) -> bool {
    let bare = |text: &str| -> String {
        let text = text.trim_start_matches("mailto:").trim_start_matches("tel:");
        let text = text.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
        text.trim_end_matches('/').to_lowercase()
    };
    bare(words) == bare(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(html: &str) -> String {
        from_page(html).unwrap().own
    }

    #[test]
    fn what_the_hub_wrote_comes_back_as_it_was() {
        for text in [
            "Hi **Kim**, see https://a.example/x.\nBye",
            "Hi!\n\nWe need:\n- _milk_\n- ~~eggs~~ bread\nThanks!\n\nBo",
            "1. one\n2. two\n\nRead [this](https://a.example), please.",
            "> yours\nmine",
            "2 * 3 * 4 and C:\\new",
        ] {
            let back = own(&hub_format::to_page(text));
            assert_eq!(hub_format::to_page(&back), hub_format::to_page(text), "{back}");
        }
    }

    #[test]
    fn lines_end_where_they_ended() {
        let gmail = "<div dir=\"ltr\">Hi Bo,<div><br></div><div>noon is <b>fine</b>.</div><div>I&#39;ll bring  the\n
            <i>cake </i>and juice&nbsp;<img class=\"an1\" alt=\"🍰\" src=\"https://x.example/a.png\"></div><div><br></div>\
            <div><br></div><ul><li>one</li><li>two<ul><li>half</li></ul></li></ul><div>Kim</div></div>";
        let Whole { own, repeated: below, is_styled, .. } = from_page(gmail).unwrap();
        assert_eq!(
            own,
            "Hi Bo,\n\nnoon is **fine**.\nI'll bring the _cake_ and juice 🍰\n\n\n- one\n- two\n  - half\nKim"
        );
        assert!(below.is_empty() && !is_styled);
        assert!(from_page("<p>Hi <span style=\"color: red\">Bo</span></p>").unwrap().is_styled);
        assert!(from_page("<p>Look: <img src=\"cid:a\"></p>").unwrap().is_styled);
        let twice = "<p><img src=\"cid:a\"></p><div class=\"gmail_quote\"><img src=\"cid:a\"><p style=\"background: \
                     url('cid:b')\">Hi</p></div>";
        assert_eq!(from_page(twice).unwrap().below, ["b"]);
    }

    #[test]
    fn what_it_answers_and_the_signature_are_apart() {
        let signature = "<div>-- <br><p>Bo Berg<br>Phone 123</p></div>";
        let html = format!(
            "<div>Yes, <b>gladly</b>!</div>{signature}<div class=\"gmail_quote\"><div>2027-01-04 12:00, Kim &lt;kim@x.example&gt;:\
             </div><blockquote type=\"cite\"><p>Will you come?</p><p>We have <a href=\"https://a.example\">cake</a>.</p></blockquote></div>"
        );
        let Whole { own, repeated: below, .. } = from_page(&html).unwrap();
        assert_eq!(without_signature(&own, signature).as_deref(), Some("Yes, **gladly**!"));
        assert_eq!(without_signature("Yes!\n-- \n\nBo Berg\nPhone 123\n", signature).as_deref(), Some("Yes!"));
        assert_eq!(without_signature("Yes!", signature), None);
        let body = "Will you come?\n\nWe have [cake](<https://a.example>).";
        assert!(repeats(&below, body, ""), "{below}");
        assert!(!repeats(&below.replace("Will you come?", "Will you come?\n> Yes!"), body, ""));
        assert!(!repeats(&below.replace("Will you come?", ""), body, ""), "somebody took something out");
    }
}
