//! Pages of the web and of e-books.

use htmd::{HtmlToMarkdown, node::Node};

use crate::{
    enclosed::Take,
    flow::{Block, DEEPEST, Flow, Thing},
};

/// The text of a page, and where its pictures are.
pub fn flow(html: &str) -> Option<Flow> {
    let tree = HtmlToMarkdown::new().html_to_tree(html).ok()?;
    let mut flow = Flow::default();
    walk(&tree.root(), &mut flow, false, 0);
    flow.end(0, false);
    Some(flow)
}

fn walk(node: &Node<'_>, flow: &mut Flow, is_written: bool, depth: usize) {
    if depth > DEEPEST {
        return;
    }
    if let Some(text) = node.text() {
        let text: &str = &text;
        if is_written {
            flow.say(text);
            return;
        }
        // Lines and spaces in the file mean nothing but one space.
        let words = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        if text.starts_with(|letter: char| letter.is_ascii_whitespace()) {
            flow.say(" ");
        }
        flow.say(&words);
        if !words.is_empty() && text.ends_with(|letter: char| letter.is_ascii_whitespace()) {
            flow.say(" ");
        }
        return;
    }
    let attribute = |name: &str| node.attr(name).map(|value| value.to_string());
    let tag = node.tag_name().unwrap_or_default();
    match tag {
        "script" | "style" | "noscript" | "template" | "head" | "iframe" | "math" => return,
        "br" => return flow.say("\n"),
        "img" | "image" => {
            let at = attribute("src").or_else(|| attribute("href")).or_else(|| attribute("xlink:href"));
            if let Some(at) = at {
                let about = attribute("alt").filter(|alt| !alt.is_empty()).or_else(|| attribute("title"));
                flow.show(Thing { at, about: about.unwrap_or_default(), ..Thing::default() });
            }
            return;
        }
        _ => {}
    }
    let level = match tag.as_bytes() {
        [b'h', level @ b'1'..=b'6'] => usize::from(level - b'0'),
        _ => 0,
    };
    let is_block = level > 0
        || matches!(
            tag,
            "p" | "div"
                | "li"
                | "tr"
                | "blockquote"
                | "pre"
                | "figcaption"
                | "caption"
                | "section"
                | "article"
                | "table"
                | "ul"
                | "ol"
                | "dl"
                | "dt"
                | "dd"
                | "figure"
                | "header"
                | "footer"
                | "main"
                | "aside"
                | "body"
                | "hr"
        );
    // A row is a paragraph, and what is in a cell of it only words.
    let is_cell = matches!(tag, "td" | "th");
    let outer = if is_cell { Some(flow.pause()) } else { None };
    let before = flow.blocks.len();
    if is_block {
        flow.end(0, false);
    }
    if tag == "li" {
        flow.say("- ");
    }
    for child in node.children().iter() {
        walk(&child, flow, is_written || tag == "pre", depth + 1);
    }
    if is_block {
        flow.end(level, tag == "figcaption");
    }
    if let Some(outer) = outer {
        flow.end(0, false);
        let cell = flow.join(before);
        flow.resume(format!("{outer}{cell}\t"));
    }
}

/// Pictures that are within the page itself, as when a program saved it whole.
pub fn take(page: &str, taker: &mut impl Take) -> Option<()> {
    let flow = flow(page)?;
    if flow.blocks.iter().any(|block| matches!(block, Block::Thing(_))) {
        flow.take(None, None, &mut |at| inline(at), taker);
    }
    Some(())
}

/// The content of an address that is its own content.
pub fn inline(address: &str) -> Option<Vec<u8>> {
    use base64::prelude::*;
    let (head, content) = address.strip_prefix("data:")?.split_once(',')?;
    let content: String = content.split_ascii_whitespace().collect();
    head.ends_with(";base64").then(|| BASE64_STANDARD.decode(content).ok())?
}
