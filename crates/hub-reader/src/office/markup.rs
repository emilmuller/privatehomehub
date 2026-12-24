//! What Word, PowerPoint and Excel have in common: paragraphs, drawings, charts and objects of other programs.

use roxmltree::Node;

use super::{Archive, Relations, parse};
use crate::flow::{DEEPEST, Flow, Thing};

/// What a style of a document means.
pub trait Styles {
    /// The level of a heading, or 0.
    fn level(&self, _paragraph: Node<'_, '_>) -> usize {
        0
    }

    fn is_caption(&self, _paragraph: Node<'_, '_>) -> bool {
        false
    }
}

pub struct Reader<'a, 'b, S> {
    pub archive: &'b mut Archive<'a>,
    pub relations: Relations,
    pub styles: &'b S,
    pub flow: Flow,
}

/// Lengths are in points. Smaller pictures are bullets and icons.
const SMALL: f64 = 24.;

/// An attribute, whatever its namespace is called.
pub fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|attribute| attribute.name() == name).map(|attribute| attribute.value())
}

pub fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|child| child.tag_name().name() == name)
}

fn find<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.descendants().find(|node| node.tag_name().name() == name)
}

impl<S: Styles> Reader<'_, '_, S> {
    /// Reads a node with everything in it. `about` describes the drawing it is in.
    pub fn read(&mut self, node: Node<'_, '_>, about: &str, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        let mut described = None;
        match node.tag_name().name() {
            // The same again for older programs.
            "Fallback" => return,
            "p" => {
                let outer = self.flow.pause();
                self.read_children(node, about, depth);
                let (level, is_caption) = (self.styles.level(node), self.styles.is_caption(node));
                let is_in_table = node.ancestors().take(DEEPEST).any(|node| matches!(node.tag_name().name(), "tc"));
                if is_in_table {
                    // A row is a paragraph, and this is only one in a cell of it.
                    let text = self.flow.pause();
                    let gap = if outer.is_empty() || outer.ends_with('\t') || text.is_empty() { "" } else { " " };
                    self.flow.resume(format!("{outer}{gap}{text}"));
                } else {
                    self.flow.end(level, is_caption);
                    self.flow.resume(outer);
                }
                return;
            }
            "tr" => {
                self.read_children(node, about, depth);
                return self.flow.end(0, false);
            }
            "tc" => {
                self.read_children(node, about, depth);
                return self.flow.say("\t");
            }
            "tab" if !in_properties(node) => return self.flow.say("\t"),
            "br" | "cr" => return self.flow.say("\n"),
            // Microsoft puts all text in these.
            "t" => return self.flow.say(node.text().unwrap_or_default()),
            "noBreakHyphen" => return self.flow.say("-"),
            "inline" | "anchor" | "pic" | "sp" | "graphicFrame" => {
                let says = find(node, "docPr").or_else(|| find(node, "cNvPr"));
                let words = says.and_then(|says| {
                    let words = [says.attribute("title"), says.attribute("descr")];
                    let words: Vec<&str> = words.into_iter().flatten().filter(|words| !words.is_empty()).collect();
                    (!words.is_empty()).then(|| words.join(". "))
                });
                described = words;
                let size = find(node, "extent").or_else(|| find(node, "xfrm").and_then(|place| child(place, "ext")));
                let length =
                    |name| size.and_then(|size| size.attribute(name)?.parse::<f64>().ok()).map(|it| it / 12700.);
                let is_small = length("cx").is_some_and(|x| x < SMALL) || length("cy").is_some_and(|y| y < SMALL);
                if node.tag_name().name() == "pic" && is_small {
                    return;
                }
            }
            "blip" => {
                if let Some(at) = attribute(node, "embed").and_then(|id| self.relations.get(id)) {
                    self.flow.show(Thing { at: at.clone(), about: about.into(), ..Thing::default() });
                }
                return;
            }
            "imagedata" => {
                if let Some(at) = attribute(node, "id").and_then(|id| self.relations.get(id)) {
                    let about = attribute(node, "title").unwrap_or(about).to_owned();
                    self.flow.show(Thing { at: at.clone(), about, ..Thing::default() });
                }
                return;
            }
            // Videos and sounds. A link that goes with it is the same once more.
            "media" => {
                if let Some(at) = attribute(node, "embed").and_then(|id| self.relations.get(id)) {
                    let name = at.rsplit('/').next().map(str::to_owned);
                    self.flow.show(Thing { at: at.clone(), is_file: true, name, about: about.into() });
                }
                return;
            }
            "chart" => {
                let part = attribute(node, "id").and_then(|id| self.relations.get(id)).cloned();
                if let Some(xml) = part.and_then(|part| self.archive.text(&part)) {
                    chart(&xml, &mut self.flow);
                }
                return;
            }
            // Drawings made from a list, which have their words in another part.
            "relIds" => {
                let part = attribute(node, "dm").and_then(|id| self.relations.get(id)).cloned();
                if let Some(xml) = part.and_then(|part| self.archive.text(&part))
                    && let Some(document) = parse(&xml)
                {
                    self.read(document.root(), about, depth + 1);
                }
                return;
            }
            // Something of another program, with a picture of it for those who do not have that program.
            "object" | "oleObj" => {
                let link = node.descendants().find(|node| matches!(node.tag_name().name(), "OLEObject" | "oleObj"));
                let at = link.and_then(|link| {
                    link.attributes().filter(|it| it.name() == "id").find_map(|it| self.relations.get(it.value()))
                });
                if let Some(at) = at.filter(|at| at.contains("embeddings/")) {
                    self.flow.show(Thing { at: at.clone(), is_file: true, name: None, about: about.into() });
                }
            }
            _ => {}
        }
        self.read_children(node, described.as_deref().unwrap_or(about), depth);
    }

    fn read_children(&mut self, node: Node<'_, '_>, about: &str, depth: usize) {
        for child in node.children() {
            self.read(child, about, depth + 1);
        }
    }
}

/// Where the tabs of a style are, rather than one that somebody typed.
fn in_properties(node: Node<'_, '_>) -> bool {
    node.parent().is_some_and(|parent| parent.tag_name().name() == "tabs")
}

/// The numbers of a chart as a table, which people and programs can read.
fn chart(xml: &str, flow: &mut Flow) {
    const MOST: usize = 500;
    let Some(document) = parse(xml) else { return };
    let words = |node: Option<Node<'_, '_>>| -> Vec<String> {
        // Days are numbers, and only the way to show them says so.
        let format = node.and_then(|node| find(node, "formatCode")?.text()).unwrap_or_default().to_lowercase();
        let is_day = format.contains('y') || (format.contains('d') && format.contains('m'));
        let points = node.into_iter().flat_map(|node| node.descendants());
        points
            .filter(|node| matches!(node.tag_name().name(), "v" | "t"))
            .filter_map(|node| node.text())
            .take(MOST)
            .map(|text| if is_day { day(text) } else { number(text) })
            .collect()
    };
    let title = child(document.root_element(), "chart").and_then(|chart| child(chart, "title"));
    let title = words(title).join(" ");
    let series: Vec<_> = document.descendants().filter(|node| node.tag_name().name() == "ser").take(50).collect();
    if !title.is_empty() {
        flow.say(&title);
        flow.end(0, true);
    }
    let names: Vec<String> = series.iter().map(|one| words(child(*one, "tx")).join(" ")).collect();
    let values = |one: &Node<'_, '_>| words(child(*one, "val").or_else(|| child(*one, "yVal")));
    let columns: Vec<Vec<String>> = series.iter().map(values).collect();
    let labels =
        series.first().map(|one| words(child(*one, "cat").or_else(|| child(*one, "xVal")))).unwrap_or_default();
    if names.iter().any(|name| !name.is_empty()) {
        flow.say(&format!("\t{}", names.join("\t")));
        flow.end(0, false);
    }
    for (row, label) in labels.iter().enumerate() {
        let cells = columns.iter().map(|column| column.get(row).map(String::as_str).unwrap_or_default());
        flow.say(&format!("{label}\t{}", cells.collect::<Vec<_>>().join("\t")));
        flow.end(0, false);
    }
}

fn day(text: &str) -> String {
    match text.parse() {
        Ok(number) => {
            let day = calamine::ExcelDateTime::new(number, calamine::ExcelDateTimeType::DateTime, false);
            let (year, month, day, ..) = day.to_ymd_hms_milli();
            format!("{year}-{month:02}-{day:02}")
        }
        Err(_) => text.into(),
    }
}

/// Programs save 0.1 as 0.10000000000000001.
fn number(text: &str) -> String {
    match text.parse::<f64>() {
        Ok(number) if text.len() > 12 => ((number * 1e6).round() / 1e6).to_string(),
        _ => text.strip_suffix(".0").unwrap_or(text).into(),
    }
}
