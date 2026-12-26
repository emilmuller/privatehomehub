//! Presentations of PowerPoint.

use roxmltree::Node;

use super::{
    Archive,
    markup::{Reader, Styles, attribute},
    old, parse,
    word::take_flow,
};
use crate::{enclosed::Take, flow::Flow};

struct Titles;

impl Styles for Titles {
    fn level(&self, paragraph: Node<'_, '_>) -> usize {
        let shape = paragraph.ancestors().find(|node| node.tag_name().name() == "sp");
        let place = shape.and_then(|shape| shape.descendants().find(|node| node.tag_name().name() == "ph"));
        usize::from(
            place.and_then(|place| place.attribute("type")).is_some_and(|kind| matches!(kind, "title" | "ctrTitle")),
        )
    }
}

/// Where the slides are, in the order in which they are shown.
fn order(archive: &mut Archive<'_>) -> Option<Vec<String>> {
    let xml = archive.text("ppt/presentation.xml")?;
    let relations = archive.relations("ppt/presentation.xml");
    let document = parse(&xml)?;
    let ids = document.descendants().filter(|node| node.tag_name().name() == "sldId");
    // Its number in the list is called the same without a namespace.
    let id = |node: Node<'_, '_>| {
        node.attributes().filter(|it| it.name() == "id").find_map(|it| relations.get(it.value()).cloned())
    };
    Some(ids.filter_map(id).collect())
}

/// Every slide, with what its speaker noted.
fn flows(archive: &mut Archive<'_>) -> Option<Vec<Flow>> {
    let order = order(archive);
    let is_there = order.is_some();
    let mut slides = order.unwrap_or_default();
    if slides.is_empty() {
        let name = |number| format!("ppt/slides/slide{number}.xml");
        let count = archive.names("ppt/slides/slide").len();
        slides = (1..=count).map(name).collect();
    }
    let mut flows = Vec::new();
    for slide in slides {
        let relations = archive.relations(&slide);
        let notes = relations.values().find(|at| at.contains("notesSlides/")).cloned();
        let xml = archive.text(&slide).unwrap_or_default();
        let mut reader = Reader { archive, relations, styles: &Titles, flow: Flow::default() };
        if let Some(document) = parse(&xml) {
            reader.read(document.root(), "", 0);
        }
        reader.flow.end(0, false);
        let flow = reader.flow;
        // Without the picture of the slide, which is there again.
        let notes = notes.and_then(|notes| archive.text(&notes));
        let mut noted = Reader { archive, relations: Default::default(), styles: &Titles, flow };
        if let Some(document) = notes.as_deref().and_then(parse) {
            let is_note = |node: &Node<'_, '_>| {
                let place = node.descendants().find(|node| node.tag_name().name() == "ph");
                node.tag_name().name() == "sp"
                    && place.is_some_and(|place| attribute(place, "type").is_none_or(|kind| kind == "body"))
            };
            for note in document.descendants().filter(is_note) {
                noted.read(note, "", 0);
            }
            noted.flow.end(0, false);
        }
        flows.push(noted.flow);
    }
    (is_there || !flows.is_empty()).then_some(flows)
}

pub fn texts(bytes: &[u8]) -> Option<Vec<String>> {
    texts_of(&mut Archive::open(&old::slides(bytes)?)?)
}

pub fn texts_of(archive: &mut Archive<'_>) -> Option<Vec<String>> {
    Some(flows(archive)?.iter().map(Flow::text).collect())
}

pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    let bytes = old::slides(bytes)?;
    let mut archive = Archive::open(&bytes)?;
    for (number, flow) in (1..).zip(flows(&mut archive)?) {
        take_flow(flow, Some(number), None, &mut archive, taker);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::tests::archive;

    #[test]
    fn slides_come_in_the_order_they_are_shown() {
        let slide = |text| format!("<p:s xmlns:p='p'><p:p><p:t>{text}</p:t></p:p></p:s>").into_bytes();
        let all = b"<p:p xmlns:p='p' xmlns:r='r'><p:sldId id='1' r:id='b'/><p:sldId id='2' r:id='a'/></p:p>";
        let places = b"<R><Relationship Id='a' Target='slides/slide1.xml'/>\
            <Relationship Id='b' Target='slides/slide2.xml'/></R>";
        let deck = archive(&[
            ("ppt/slides/slide1.xml", &slide("En")),
            ("ppt/slides/slide2.xml", &slide("To")),
            ("ppt/presentation.xml", all),
            ("ppt/_rels/presentation.xml.rels", places),
        ]);
        assert_eq!(texts(&deck).unwrap(), ["To\n", "En\n"]);
        let without_order = archive(&[("ppt/slides/slide1.xml", &slide("En"))]);
        assert_eq!(texts(&without_order).unwrap(), ["En\n"]);
    }
}
