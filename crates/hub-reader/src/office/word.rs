//! Documents of Word.

use std::collections::HashMap;

use roxmltree::Node;

use super::{
    Archive,
    markup::{Reader, Styles, attribute, child},
    objects, old, parse,
};
use crate::{
    enclosed::Take,
    flow::{Block, Flow},
};

/// What the styles of the document are for.
#[derive(Default)]
struct Meaning {
    levels: HashMap<String, usize>,
    captions: Vec<String>,
}

impl Meaning {
    fn of(xml: &str) -> Self {
        let mut meaning = Self::default();
        let Some(document) = parse(xml) else { return meaning };
        for style in document.descendants().filter(|node| node.tag_name().name() == "style") {
            let Some(id) = attribute(style, "styleId") else { continue };
            // Names are the same in all languages, unlike what the program shows.
            let name = child(style, "name").and_then(|name| attribute(name, "val")).unwrap_or_default().to_lowercase();
            let level = child(style, "pPr").and_then(level).or_else(|| name.strip_prefix("heading ")?.parse().ok());
            let level = level.or((name == "title").then_some(1));
            if let Some(level) = level.filter(|level| (1..=9).contains(level)) {
                meaning.levels.insert(id.into(), level);
            }
            if name == "caption" {
                meaning.captions.push(id.into());
            }
        }
        meaning
    }
}

/// As set in the properties of a paragraph or a style.
fn level(properties: Node<'_, '_>) -> Option<usize> {
    // The tenth level is that of the text.
    let level: usize = attribute(child(properties, "outlineLvl")?, "val")?.parse().ok()?;
    (level < 9).then_some(level + 1)
}

fn style<'a>(paragraph: Node<'a, '_>) -> Option<&'a str> {
    attribute(child(child(paragraph, "pPr")?, "pStyle")?, "val")
}

impl Styles for Meaning {
    fn level(&self, paragraph: Node<'_, '_>) -> usize {
        let own = child(paragraph, "pPr").and_then(level);
        own.or_else(|| self.levels.get(style(paragraph)?).copied()).unwrap_or_default()
    }

    fn is_caption(&self, paragraph: Node<'_, '_>) -> bool {
        style(paragraph).is_some_and(|style| self.captions.iter().any(|caption| caption == style))
    }
}

/// The document, and what stands at the top and the bottom of its pages.
fn flows(archive: &mut Archive<'_>) -> Option<Vec<Flow>> {
    let meaning = Meaning::of(&archive.text("word/styles.xml").unwrap_or_default());
    let mut parts = archive.names("word/");
    parts.retain(|name| {
        let name = name.trim_start_matches("word/");
        name.ends_with(".xml")
            && ["header", "footer", "footnotes", "endnotes"].iter().any(|start| name.starts_with(start))
    });
    parts.sort();
    parts.insert(0, "word/document.xml".into());
    let mut flows = Vec::new();
    for part in parts {
        let xml = archive.text(&part);
        let xml = if flows.is_empty() { xml? } else { xml.unwrap_or_default() };
        let document = parse(&xml);
        if flows.is_empty() && document.is_none() {
            return None;
        }
        let Some(document) = document else { continue };
        let relations = archive.relations(&part);
        let mut reader = Reader { archive, relations, styles: &meaning, flow: Flow::default() };
        reader.read(document.root(), "", 0);
        reader.flow.end(0, false);
        flows.push(reader.flow);
    }
    Some(flows)
}

pub fn text(bytes: &[u8]) -> Option<String> {
    if old::is_rich_text(bytes) {
        return old::rich_text(bytes);
    }
    text_of(&mut Archive::open(&old::word(bytes)?)?)
}

pub fn text_of(archive: &mut Archive<'_>) -> Option<String> {
    let mut whole = String::new();
    // Letterheads often have the only mention of who a document is from.
    for flow in flows(archive)? {
        let text = flow.text();
        if !whole.contains(text.trim()) {
            whole += &text;
        }
    }
    Some(whole)
}

pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    if old::is_rich_text(bytes) {
        return Some(());
    }
    let bytes = old::word(bytes)?;
    let mut archive = Archive::open(&bytes)?;
    for flow in flows(&mut archive)? {
        take_flow(flow, None, None, &mut archive, taker);
    }
    Some(())
}

/// Takes everything out of a part. Things of other programs are unwrapped first.
pub fn take_flow(
    mut flow: Flow,
    page: Option<u32>,
    under: Option<String>,
    archive: &mut Archive<'_>,
    taker: &mut impl Take,
) {
    let mut unwrapped = HashMap::new();
    for block in &mut flow.blocks {
        if let Block::Thing(thing) = block
            && thing.is_file
            && thing.name.is_none()
            && let Some((name, content)) = objects::open(archive, &thing.at)
        {
            thing.name = Some(name);
            unwrapped.insert(thing.at.clone(), content);
        }
    }
    // What nobody can open is of no use.
    flow.blocks.retain(|block| !matches!(block, Block::Thing(thing) if thing.is_file && thing.name.is_none()));
    flow.take(page, under, &mut |at| unwrapped.remove(at).or_else(|| archive.bytes(at)), taker);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::tests::archive;

    #[test]
    fn rows_of_a_table_stay_together() {
        let table = "<w:tbl><w:tr><w:tc><w:p><w:t>Kjele</w:t></w:p></w:tc><w:tc><w:p><w:t>2019</w:t></w:p></w:tc></w:tr>\
            <w:tr><w:tc><w:p><w:t>Tak</w:t></w:p></w:tc><w:tc><w:p><w:t>2004</w:t></w:p></w:tc></w:tr></w:tbl>";
        let styles = "<w:s xmlns:w='w'><w:style w:styleId='Overskrift1'><w:name w:val='heading 1'/></w:style></w:s>";
        let title = "<w:p><w:pPr><w:pStyle w:val='Overskrift1'/></w:pPr><w:t>Hus</w:t></w:p>";
        let document = format!("<w:d xmlns:w='w'>{title}{table}</w:d>");
        let head = "<w:d xmlns:w='w'><w:p><w:t>Takst AS</w:t></w:p></w:d>";
        let parts = [("word/document.xml", document.as_str()), ("word/header1.xml", head), ("word/styles.xml", styles)];
        let text = text(&archive(&parts.map(|(name, xml)| (name, xml.as_bytes())))).unwrap();
        assert_eq!(text, "# Hus\nKjele\t2019\nTak\t2004\nTakst AS\n");
    }

    #[test]
    fn a_box_is_read_once() {
        let box_of = |tag| format!("<w:{tag}><w:p><w:t>In the box</w:t></w:p></w:{tag}>");
        let both = format!("<m:Choice>{}</m:Choice><m:Fallback>{}</m:Fallback>", box_of("a"), box_of("b"));
        let document = format!("<w:d xmlns:w='w' xmlns:m='m'><w:p><w:t>Around</w:t>{both}<w:t> it</w:t></w:p></w:d>");
        let text = text(&archive(&[("word/document.xml", document.as_bytes())])).unwrap();
        assert_eq!(text, "In the box\nAround it\n");
    }
}
