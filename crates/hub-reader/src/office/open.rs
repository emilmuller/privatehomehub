//! What LibreOffice and others write.

use std::collections::HashMap;

use roxmltree::Node;

use super::{Archive, beside, markup::attribute, markup::child, parse, word::take_flow};
use crate::{
    enclosed::Take,
    flow::{DEEPEST, Flow, Thing},
};

/// A document that is cut into slides or sheets has a page for each, and others are one.
fn flows(archive: &mut Archive<'_>) -> Option<Vec<(Option<String>, Flow)>> {
    let xml = archive.text("content.xml")?;
    let document = parse(&xml)?;
    let body = document.descendants().find(|node| node.tag_name().name() == "body").unwrap_or(document.root());
    let kind = body.children().find(|node| node.is_element());
    let part = kind.and_then(|kind| match kind.tag_name().name() {
        "presentation" | "drawing" => Some((kind, "page")),
        "spreadsheet" => Some((kind, "table")),
        _ => None,
    });
    let pages: Vec<Node<'_, '_>> = match part {
        Some((kind, part)) => kind.children().filter(|node| node.tag_name().name() == part).collect(),
        None => vec![body],
    };
    let is_table = part.is_some_and(|(_, part)| part == "table");
    // Whoever makes a paragraph wider gets a style that comes from the one with a meaning.
    let styles = document.descendants().filter(|node| node.tag_name().name() == "style");
    let styles = styles.filter_map(|style| Some((attribute(style, "name")?, attribute(style, "parent-style-name")?)));
    let styles: HashMap<&str, &str> = styles.collect();
    let mut flows = Vec::new();
    for page in pages {
        let mut reader = Reader { archive, flow: Flow::default(), styles: &styles, is_table };
        reader.read(page, "", 0);
        reader.flow.end(0, false);
        // Only sheets have names that people gave them.
        let name = attribute(page, "name").filter(|_| is_table);
        flows.push((name.map(str::to_owned), reader.flow));
    }
    Some(flows)
}

struct Reader<'a, 'b> {
    archive: &'b mut Archive<'a>,
    flow: Flow,
    /// What each style comes from.
    styles: &'b HashMap<&'b str, &'b str>,
    /// Another part reads the cells.
    is_table: bool,
}

impl Reader<'_, '_> {
    fn read(&mut self, node: Node<'_, '_>, about: &str, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        if node.is_text() {
            if node.ancestors().take(DEEPEST).any(|node| matches!(node.tag_name().name(), "p" | "h")) {
                self.flow.say(node.text().unwrap_or_default());
            }
            return;
        }
        let mut described = None;
        match node.tag_name().name() {
            // What was deleted, what is said about the text, and descriptions, which belong to their picture.
            "tracked-changes" | "annotation" | "title" | "desc" | "styles" | "forms" | "label-separator" => return,
            "table-row" if self.is_table => {
                for frame in node.descendants().filter(|node| node.tag_name().name() == "frame") {
                    self.read(frame, about, depth + 1);
                }
                return;
            }
            "p" | "h" => {
                let outer = self.flow.pause();
                self.read_children(node, about, depth);
                let level = attribute(node, "outline-level").and_then(|level| level.parse().ok());
                let level = if node.tag_name().name() == "h" { level.unwrap_or(1) } else { 0 };
                if node.ancestors().take(DEEPEST).any(|node| node.tag_name().name() == "table-cell") {
                    let text = self.flow.pause();
                    let gap = if outer.is_empty() || outer.ends_with('\t') || text.is_empty() { "" } else { " " };
                    return self.flow.resume(format!("{outer}{gap}{text}"));
                }
                let style = attribute(node, "style-name").unwrap_or_default();
                let style = self.styles.get(style).copied().unwrap_or(style);
                let is_title =
                    style == "Title" || node.ancestors().any(|node| attribute(node, "class") == Some("title"));
                let is_caption = matches!(style, "Caption" | "Illustration" | "Figure" | "Drawing");
                self.flow.end(if is_title { 1 } else { level }, is_caption);
                return self.flow.resume(outer);
            }
            "table-row" => {
                self.read_children(node, about, depth);
                return self.flow.end(0, false);
            }
            "table-cell" => {
                self.read_children(node, about, depth);
                return self.flow.say("\t");
            }
            "s" => {
                let count = attribute(node, "c").and_then(|count| count.parse().ok()).unwrap_or(1_usize);
                return self.flow.say(&" ".repeat(count.min(100)));
            }
            "tab" => return self.flow.say("\t"),
            "line-break" => return self.flow.say("\n"),
            "frame" => {
                let words = ["title", "desc"].map(|name| child(node, name).and_then(|node| node.text()));
                let words: Vec<&str> = words.into_iter().flatten().filter(|words| !words.is_empty()).collect();
                described = (!words.is_empty()).then(|| words.join(". "));
                // An object of another program comes first, and then a picture of it. A chart has its words in the object.
                if let Some(object) = child(node, "object").or_else(|| child(node, "object-ole")) {
                    let about = described.as_deref().unwrap_or(about);
                    if let Some(at) = attribute(object, "href").map(|at| beside("content.xml", at)) {
                        self.object(&at, depth);
                    }
                    if let Some(picture) = child(node, "image") {
                        self.read(picture, about, depth + 1);
                    }
                    return;
                }
            }
            "image" => {
                if let Some(at) = attribute(node, "href").filter(|at| !at.contains("://")) {
                    let at = beside("content.xml", at);
                    self.flow.show(Thing { at, about: about.into(), ..Thing::default() });
                    // The same in other formats follows.
                    return;
                }
            }
            "plugin" => {
                if let Some(at) = attribute(node, "href").filter(|at| !at.contains("://")) {
                    let at = beside("content.xml", at);
                    let name = at.rsplit('/').next().map(str::to_owned);
                    self.flow.show(Thing { at, is_file: true, name, about: about.into() });
                }
                return;
            }
            _ => {}
        }
        self.read_children(node, described.as_deref().unwrap_or(about), depth);
    }

    fn read_children(&mut self, node: Node<'_, '_>, about: &str, depth: usize) {
        let mut has_picture = false;
        for child in node.children() {
            if child.tag_name().name() == "image" && std::mem::replace(&mut has_picture, true) {
                continue;
            }
            self.read(child, about, depth + 1);
        }
    }

    /// The words of a chart or a formula within the document.
    fn object(&mut self, at: &str, depth: usize) {
        if let Some(xml) = self.archive.text(&format!("{at}/content.xml"))
            && let Some(document) = parse(&xml)
        {
            let is_table = std::mem::take(&mut self.is_table);
            let outer = self.flow.pause();
            self.read(document.root(), "", depth + 1);
            self.flow.end(0, false);
            self.flow.resume(outer);
            self.is_table = is_table;
        }
    }
}

pub fn texts(bytes: &[u8]) -> Option<Vec<String>> {
    texts_of(&mut Archive::open(bytes)?)
}

pub fn texts_of(archive: &mut Archive<'_>) -> Option<Vec<String>> {
    Some(flows(archive)?.iter().map(|(_, flow)| flow.text()).collect())
}

pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    let mut archive = Archive::open(bytes)?;
    let flows = flows(&mut archive)?;
    let is_cut = flows.len() > 1;
    for (number, (name, flow)) in (1..).zip(flows) {
        take_flow(flow, is_cut.then_some(number), name, &mut archive, taker);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::tests::archive;

    #[test]
    fn headings_and_spaces() {
        let text = "<o xmlns:t='t'><t:h>Hei</t:h><t:p>Vi<t:s/><t:span>ses</t:span></t:p></o>";
        assert_eq!(texts(&archive(&[("content.xml", text.as_bytes())])).unwrap(), ["# Hei\nVi ses\n"]);
    }
}
