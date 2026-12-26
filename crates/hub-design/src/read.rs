//! From the HTML that the AI writes to a design.
//!
//! `prelude.js` in `hub-screens` has already taken the HTML apart, so what comes in is a tree of elements. Whatever the
//! program filled in is a value in that tree and never becomes HTML, so words from an email stay words.

use std::collections::BTreeSet;

use hub_protocol::{
    design::{Align, Amount, Ink, Length, LiveText, Node, Order, Photo, Place, Role, Span, TimePart},
    screens::{Act, Part},
};
use jiff::tz::TimeZone;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    classes::{Class, Turn, class},
    css,
    doubts::{compare, is_icon, no_icon},
    look::{Display, Inherited, Look, Marker, Track, always},
    shapes,
    values::{exact_times, length, moment},
};

/// A design with more in it is too much for a screen, and for whoever looks at it.
const MOST_NODES: usize = 4000;
const DEEPEST: usize = 40;

/// Reads designs and collects what an app will not show the way it was meant.
pub struct Reader<'a> {
    pub zone: &'a TimeZone,
    pub doubts: BTreeSet<String>,
    nodes: usize,
}

type Read<T> = Result<T, String>;

/// Something in a line of words.
enum Piece {
    Words(Vec<Span>),
    Box(Placed),
}

/// Something in a box, and whether it lies behind the others there or in front of them.
struct Placed {
    node: Node,
    layer: i32,
}

impl From<Node> for Placed {
    fn from(node: Node) -> Self {
        Self { node, layer: 0 }
    }
}

impl<'a> Reader<'a> {
    pub fn new(zone: &'a TimeZone) -> Self {
        Self { zone, doubts: BTreeSet::new(), nodes: 0 }
    }

    /// Reads everything inside of one template. Several things in it lie below each other.
    pub fn read(&mut self, inside: &[Value]) -> Read<Node> {
        let mut nodes = in_layers(self.block(inside, Inherited::default(), 0)?);
        Ok(if nodes.len() == 1 { nodes.remove(0) } else { Node { inside: nodes, ..Node::default() } })
    }

    pub fn doubt(&mut self, words: impl Into<String>) {
        self.doubts.insert(words.into());
    }

    fn count(&mut self, depth: usize) -> Read<()> {
        self.nodes += 1;
        if self.nodes > MOST_NODES {
            return Err(format!(
                "A design can have at most {MOST_NODES} elements. Show less, or use list(…) or table(…)"
            ));
        }
        if depth > DEEPEST { Err(format!("Elements can be at most {DEEPEST} deep in each other")) } else { Ok(()) }
    }

    /// One below the other. Words, and what stands among them, are put into lines.
    fn block(&mut self, inside: &[Value], from: Inherited, depth: usize) -> Read<Vec<Placed>> {
        let mut nodes = Vec::new();
        let mut line = Vec::new();
        let last = inside.len().saturating_sub(1);
        for (number, value) in inside.iter().enumerate() {
            let turn = Turn { number, is_last: number == last };
            match self.piece(value, from, turn, depth)? {
                Some(piece) => line.push(piece),
                None => {
                    nodes.extend(lined_up(std::mem::take(&mut line), from));
                    nodes.extend(self.node(value, from, turn, depth)?.map(|mut placed| {
                        // Those are only as wide as what is in them, also as a block.
                        if !matches!(value["tag"].as_str(), Some("button" | "table")) {
                            fill(&mut placed.node);
                        }
                        placed
                    }));
                }
            }
        }
        nodes.extend(lined_up(line, from));
        Ok(nodes)
    }

    /// Everything has a place of its own.
    fn apart(&mut self, inside: &[Value], from: Inherited, depth: usize) -> Read<Vec<Placed>> {
        let mut nodes = Vec::new();
        let there: Vec<_> =
            inside.iter().filter(|value| value.as_str().is_none_or(|text| !text.trim().is_empty())).collect();
        let last = there.len().saturating_sub(1);
        for (number, value) in there.into_iter().enumerate() {
            let turn = Turn { number, is_last: number == last };
            match self.piece(value, from, turn, depth)? {
                // Where it goes is up to the box around it.
                Some(Piece::Box(placed)) => nodes.push(placed),
                Some(words) => nodes.extend(lined_up(vec![words], from)),
                None => nodes.extend(self.node(value, from, turn, depth)?),
            }
        }
        Ok(nodes)
    }

    /// Words, or something that stands in a line with them. None for everything that needs a line of its own.
    fn piece(&mut self, value: &Value, from: Inherited, turn: Turn, depth: usize) -> Read<Option<Piece>> {
        if let Some(text) = value.as_str() {
            return Ok(Some(Piece::Words(vec![Span { text: from.case.of(&squeezed(text)), ..Span::default() }])));
        }
        if let Some(live) = value.get("live") {
            let live = self.live(live)?;
            let (text, _) = live.now(jiff::Timestamp::now());
            return Ok(Some(Piece::Words(vec![Span { text, live: Some(live), ..Span::default() }])));
        }
        let tag = value["tag"].as_str().unwrap_or_default();
        if tag == "br" {
            return Ok(Some(Piece::Words(vec![Span { text: "\n".into(), ..Span::default() }])));
        }
        if !INLINE.contains(&tag) {
            // A box that says so itself, such as a badge.
            if tag == "div" && ["inline-flex", "inline-block"].iter().any(|word| has_class(value, word)) {
                return Ok(self.node(value, from, turn, depth)?.map(Piece::Box));
            }
            return Ok(None);
        }
        let mut look = self.look(value, turn)?;
        if look.display == Display::None {
            return Ok(Some(Piece::Words(vec![])));
        }
        let press = self.press(value)?;
        look.finish();
        let is_plain = look.display == Display::Block
            && look.node.place == Default::default()
            && look.space == [0.; 2]
            && look.leading.is_none()
            && look.node.moves.is_none()
            && look.node.about.is_none()
            && has_only_ink(&look)
            && look.node.over.back.is_none()
            && !(press.is_some() && tag == "button");
        if is_plain {
            let inner = Inherited { case: look.case.unwrap_or(from.case), ..from };
            let mut spans = Vec::new();
            for (number, inside) in children(value).iter().enumerate() {
                match self.piece(inside, inner, Turn { number, is_last: false }, depth + 1)? {
                    Some(Piece::Words(more)) => spans.extend(more),
                    // There is a box in it, so it is one, too.
                    _ => return Ok(self.node(value, from, turn, depth)?.map(Piece::Box)),
                }
            }
            let Node { paint, text, .. } = &look.node;
            for span in &mut spans {
                span.color = span.color.or(paint.color);
                span.weight = span.weight.or(text.weight);
                span.italic |= text.italic == Some(true);
                span.mono |= text.mono == Some(true);
                span.underline |= paint.underline || press.is_some() && paint.color.is_none();
                span.strike |= matches!(tag, "s" | "del" | "strike") || has_class(value, "line-through");
                if let Some(hub_protocol::design::Fill::Plain(ink)) = paint.back {
                    span.back = span.back.or(Some(ink));
                }
                if span.press.is_none() && press.is_some() {
                    span.press.clone_from(&press);
                    span.color = span.color.or(Some(Ink::role(Role::AccentText)));
                }
            }
            return Ok(Some(Piece::Words(spans)));
        }
        Ok(self.node(value, from, turn, depth)?.map(Piece::Box))
    }

    /// One element with everything in it.
    fn node(&mut self, value: &Value, from: Inherited, turn: Turn, depth: usize) -> Read<Option<Placed>> {
        self.count(depth)?;
        if value.get("part").is_some() {
            let name = value["part"].as_str().unwrap_or("part");
            let part: Part = serde_json::from_value(value.clone()).map_err(|error| format!("{name}: {error}"))?;
            let understood = serde_json::to_value(&part).unwrap_or_default();
            let mut doubts = Vec::new();
            compare(value, &understood, name, &mut doubts);
            self.doubts.extend(doubts);
            return Ok(Some(Node { part: Some(Box::new(part)), ..Node::default() }.into()));
        }
        let Some(tag) = value["tag"].as_str() else {
            return Err(format!("html`…` cannot show {}", short(value)));
        };
        if let Some(instead) = instead_of(tag) {
            self.doubt(format!("<{tag}> does nothing here. {instead}"));
            return Ok(None);
        }
        let mut look = self.look(value, turn)?;
        if look.display == Display::None {
            return Ok(None);
        }
        if tag == "button" && look.display != Display::Flex {
            // As in a browser, also from top to bottom.
            look.node.place.justify = look.node.place.justify.or(Some(Align::Center));
        }
        let attrs = &value["attrs"];
        let (press, undo) = (self.press(value)?, self.undo(value)?);
        let inner = from.inside(&mut look);
        let inside = children(value);
        match tag {
            "svg" => {
                let mut drawing = shapes::drawing(self, value, &look)?;
                let [_, _, width, height] = drawing.view;
                let place = &mut look.node.place;
                for (name, size) in [("width", &mut place.width), ("height", &mut place.height)] {
                    if size.is_none()
                        && let Some(given) = attrs[name].as_str()
                    {
                        *size = length(given);
                    }
                }
                if place.width.is_none() || place.height.is_none() {
                    place.ratio = place.ratio.or(Some(width / height));
                }
                if place.width.is_none() && place.height.is_none() {
                    place.width = Some(Length::Share(Amount::Always(1.)));
                }
                if !drawing.stretch && attrs["preserveAspectRatio"] == "none" {
                    drawing.stretch = true;
                }
                look.node.drawing = Some(drawing);
            }
            "icon" => {
                let name =
                    ["name", "data-lucide", "icon"].iter().find_map(|name| attrs[*name].as_str()).unwrap_or_default();
                if !is_icon(name) {
                    self.doubt(no_icon(name));
                }
                let place = &mut look.node.place;
                place.width = place.width.or(Some(Length::Points(Amount::Always(16.))));
                place.height = place.height.or(place.width);
                look.node.paint.color = look.node.paint.color.or(look.fill).or(look.stroke);
                look.node.icon = Some(name.to_owned());
            }
            "img" | "photo" => {
                let given = ["id", "photo", "src"].iter().find_map(|name| attrs[*name].as_str()).unwrap_or_default();
                let Ok(id) = given.parse::<Uuid>() else {
                    self.doubt(format!(
                        "<{tag}> shows a photo of the family by its id: <photo id=${{id}} class=\"w-full h-40\" />. \
                         Pictures from addresses are not shown"
                    ));
                    return Ok(None);
                };
                look.node.photo = Some(Photo { id, whole: has_class(value, "object-contain") });
                let place = &mut look.node.place;
                if place.height.is_none() && place.ratio.is_none() && !place.floats {
                    place.ratio = Some(4. / 3.);
                }
            }
            "hr" => {
                let place = &mut look.node.place;
                place.height = place.height.or(Some(Length::Points(Amount::Always(1.))));
                if look.node.paint.back.is_none() {
                    let ink = look.node.paint.border_color.take().unwrap_or(Ink::role(Role::Line));
                    look.node.paint.back = Some(hub_protocol::design::Fill::Plain(ink));
                }
                look.node.paint.border = [0.; 4];
            }
            // A button without any look of its own is one of the app.
            "button" if attrs["class"].is_null() && attrs["style"].is_null() && inside.iter().all(Value::is_string) => {
                let label = words_of(inside);
                let Some(press) = press else {
                    return Err(format!("The button “{label}” needs press=${{act(…)}}"));
                };
                let button =
                    hub_protocol::screens::Button { label, icon: None, primary: false, danger: false, press, undo };
                return Ok(Some(Node { part: Some(Box::new(Part::Button(button))), ..Node::default() }.into()));
            }
            _ => {
                let is_block = look.display != Display::Flex;
                let mut nodes = in_layers(if is_block {
                    self.block(inside, inner, depth + 1)?
                } else {
                    self.apart(inside, inner, depth + 1)?
                });
                if let Some(marker) = look.marker {
                    marked(&mut nodes, marker);
                }
                if tag == "tr" {
                    for cell in nodes.iter_mut().filter(|cell| cell.place.width.is_none()) {
                        cell.place.grow = cell.place.grow.or(Some(1.));
                        cell.place.basis = cell.place.basis.or(Some(Length::Points(Amount::Always(0.))));
                    }
                }
                arrange(&mut look, &mut nodes);
                // Words alone need no box around them that only holds words.
                if let [only] = &mut nodes[..]
                    && is_block
                    && look.node.place.justify.is_none()
                    && *only == (Node { words: only.words.clone(), ..Node::default() })
                {
                    look.node.words = std::mem::take(&mut only.words);
                } else {
                    look.node.inside = nodes;
                }
            }
        }
        look.finish();
        let mut node = look.node;
        keep_shape(&mut node.place);
        node.press = press;
        node.undo = undo;
        if node.press.is_some() && node.about.is_none() && node.inside.iter().all(|inside| inside.words.is_empty()) {
            let mut has_words = false;
            node.each(&mut |inside| has_words |= !inside.words.is_empty() || inside.part.is_some());
            if !has_words {
                self.doubt(format!("Say what a press on <{tag}> does, with title=\"…\""));
            }
        }
        node.place.shrink = node.place.shrink.or_else(|| {
            // What has a size of its own keeps it, or a circle would become an egg when there is little room.
            let is_fixed = always(node.place.width).is_some() && node.words.is_empty();
            is_fixed.then_some(0.)
        });
        Ok(Some(Placed { node: moved(node, look.shift, &mut self.doubts), layer: look.layer }))
    }

    /// What the classes, the style and the element itself say.
    pub(crate) fn look(&mut self, value: &Value, turn: Turn) -> Read<Look> {
        let mut look = Look::default();
        let tag = value["tag"].as_str().unwrap_or_default();
        let attrs = &value["attrs"];
        let given = ["class", "className"].iter().find_map(|name| attrs[*name].as_str()).unwrap_or_default();
        born(&mut look, tag, given.is_empty() && attrs["style"].is_null());
        if tag == "img" || tag == "photo" {
            look.node.photo = Some(Photo { id: Uuid::nil(), whole: false });
        }
        let given = exact_times(given, self.zone)?;
        let mut names: Vec<_> = given.split_whitespace().collect();
        // In a style sheet, those for one side come after those for all of them, wherever somebody writes them.
        names.sort_by_key(|name| rank(name));
        for name in names {
            match class(&mut look, name, turn) {
                Class::Done => {}
                Class::Unknown => self.doubt(format!("The class “{name}” does nothing here")),
                Class::Width => self.doubt(format!(
                    "The class “{name}” does nothing here, because a design is only as wide as its place. Let things wrap, \
                     for example with grid-cols-[repeat(auto-fit,minmax(160px,1fr))]"
                )),
            }
        }
        if let Some(style) = attrs["style"].as_str() {
            for unknown in css::style(&mut look, &exact_times(style, self.zone)?) {
                self.doubt(format!("The style “{unknown}” does nothing here"));
            }
        }
        look.node.about = ["title", "aria-label", "about", "alt"]
            .iter()
            .find_map(|name| attrs[*name].as_str())
            .map(str::to_owned)
            .filter(|words| !words.trim().is_empty());
        if let Some(attrs) = attrs.as_object() {
            for name in attrs.keys().filter(|name| !is_known_attribute(name, tag)) {
                self.doubt(format!("{name}=… does nothing on <{tag}>"));
            }
        }
        Ok(look)
    }

    pub(crate) fn press(&mut self, value: &Value) -> Read<Option<Act>> {
        let (tag, attrs) = (value["tag"].as_str().unwrap_or_default(), &value["attrs"]);
        for name in ["press", "onclick", "onClick", "on-click"] {
            if let Some(act) = act(tag, name, &attrs[name])? {
                return Ok(Some(act));
            }
        }
        let Some(address) = attrs["href"].as_str().filter(|_| tag == "a") else { return Ok(None) };
        if !crate::is_safe_link(address) {
            self.doubt(format!("The link to “{address}” does nothing. It has to begin with https://"));
            return Ok(None);
        }
        Ok(Some(Act::Link(address.to_owned())))
    }

    /// The way back from what a press on it does.
    fn undo(&mut self, value: &Value) -> Read<Option<Act>> {
        let tag = value["tag"].as_str().unwrap_or_default();
        match act(tag, "undo", &value["attrs"]["undo"])? {
            Some(other) if !matches!(other, Act::Run { .. }) => {
                Err(format!("undo on <{tag}> has to be act(…) in ${{}}"))
            }
            undo => Ok(undo),
        }
    }

    pub(crate) fn live(&self, given: &Value) -> Read<LiveText> {
        let at = |given: &Value| {
            let text = given.as_str().map(str::to_owned).unwrap_or_else(|| given.to_string());
            moment(&text, self.zone)
                .ok_or_else(|| format!("“{text}” is no moment. Write 2026-12-24T18:00 or an exact time"))
        };
        if let Some(until) = given.get("until") {
            let part = match given["part"].as_str() {
                None => None,
                Some("days") => Some(TimePart::Days),
                Some("hours") => Some(TimePart::Hours),
                Some("minutes") => Some(TimePart::Minutes),
                Some("seconds") => Some(TimePart::Seconds),
                Some("rough") => Some(TimePart::Rough),
                Some(other) => {
                    return Err(format!("countdown: “{other}” is not days, hours, minutes, seconds or rough"));
                }
            };
            return Ok(LiveText::Until { at: at(until)?, part });
        }
        if let Some(since) = given.get("since") {
            return Ok(LiveText::Since(at(since)?));
        }
        let zone = match given["clock"].as_str() {
            Some(zone) => TimeZone::get(zone).map_err(|_| format!("clock: there is no time zone called “{zone}”"))?,
            None => self.zone.clone(),
        };
        let zone = zone.iana_name().unwrap_or("UTC").to_owned();
        Ok(LiveText::Clock { zone, seconds: given["seconds"] == true })
    }
}

/// What can stand in a line with words.
const INLINE: &[&str] = &[
    "span", "b", "strong", "i", "em", "u", "s", "del", "strike", "ins", "small", "code", "kbd", "mark", "a", "label",
    "time", "sub", "sup", "abbr", "cite", "q", "var", "samp", "data",
];

/// What to use for something that an app does not draw.
fn instead_of(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "input" | "select" | "textarea" | "form" | "option" | "fieldset" => {
            "Use ${form(…)}, ${fields(…)}, ${search(…)} or ${slider(…)} there"
        }
        "script" => "A press does what act(…) and set(…) say, and the hub shows it again",
        "style" | "link" => "Use the classes of Tailwind, or style=\"…\"",
        "iframe" | "object" | "embed" | "video" | "audio" | "canvas" | "picture" | "source" => {
            "Use <svg>, <photo id=…>, or a ready-made part in ${}"
        }
        "progress" | "meter" => "Use ${progress(…)}, or a <div> in another one with style=\"width: 40%\"",
        "dialog" | "template" | "slot" | "portal" => "Use dialog(…) as what a press does",
        _ => return None,
    })
}

/// What an element looks like before anybody says anything about it. `is_bare` if nobody does.
fn born(look: &mut Look, tag: &str, is_bare: bool) {
    let node = &mut look.node;
    let text = &mut node.text;
    let mut heading = |size: f32, line: f32, weight: u16| {
        if is_bare {
            (text.size, text.line, text.weight) = (Some(size), Some(line), Some(weight));
        } else {
            text.weight = Some(weight);
        }
    };
    match tag {
        "h1" => heading(24., 32., 600),
        "h2" => heading(20., 28., 600),
        "h3" => heading(17., 24., 600),
        "h4" | "h5" | "h6" | "th" => heading(15., 21., 600),
        "b" | "strong" => text.weight = Some(600),
        "i" | "em" | "cite" | "var" => text.italic = Some(true),
        "u" | "ins" => node.paint.underline = true,
        "small" => text.size = is_bare.then_some(12.),
        "code" | "kbd" | "samp" | "pre" => text.mono = Some(true),
        "mark" => {
            node.paint.back = Some(hub_protocol::design::Fill::Plain(Ink::hue(hub_protocol::design::Hue::Yellow, 200)));
        }
        "tr" => (look.display, node.place.order) = (Display::Flex, Order::Right),
        "button" => {
            // As in a browser, what is in it stands in the middle.
            node.text.align = Some(Align::Center);
            look.display = Display::InlineBlock;
        }
        "center" => node.text.align = Some(Align::Center),
        _ => {}
    }
}

/// What has the shape of 4:3 also has it where it cannot get any wider. Nothing that lays out boxes sees to that.
fn keep_shape(place: &mut Place) {
    let Some(ratio) = place.ratio else { return };
    let times = |most: Option<Length>, by: f32| match most? {
        Length::Points(Amount::Always(most)) => Some(Length::Points(Amount::Always(most * by))),
        _ => None,
    };
    match (place.width, place.height) {
        (Some(_), None) => place.most[1] = place.most[1].or(times(place.most[0], 1. / ratio)),
        (None, Some(_)) => place.most[0] = place.most[0].or(times(place.most[1], ratio)),
        _ => {}
    }
}

/// What is in an attribute that says what happens.
fn act(tag: &str, name: &str, given: &Value) -> Read<Option<Act>> {
    match given {
        Value::Null => Ok(None),
        Value::Object(_) => {
            serde_json::from_value(given.clone()).map(Some).map_err(|error| format!("{name} on <{tag}>: {error}"))
        }
        _ => {
            Err(format!("{name} on <{tag}> has to be act(…), set(…), dialog(…), ask(…), screen(…) or link(…) in ${{}}"))
        }
    }
}

fn is_known_attribute(name: &str, tag: &str) -> bool {
    const ALL: &[&str] = &[
        "class",
        "className",
        "style",
        "title",
        "about",
        "alt",
        "press",
        "undo",
        "onclick",
        "onClick",
        "on-click",
        "id",
        "key",
        "role",
        "name",
        "type",
        "href",
        "target",
        "rel",
        "src",
        "photo",
        "icon",
        "width",
        "height",
        "loading",
        "colspan",
        "rowspan",
        "datetime",
        "lang",
        "dir",
        "tabindex",
        "draggable",
        "for",
        "scope",
        "value",
        "xmlns",
    ];
    // Shapes have many of them, and are read on their own.
    ALL.contains(&name) || name.starts_with("aria-") || name.starts_with("data-") || tag == "svg"
}

/// General classes first, then those that say something about a part of the same.
fn rank(name: &str) -> u8 {
    let name = name.rsplit(':').next().unwrap_or(name).trim_start_matches(['-', '!']);
    match name {
        "flex" | "inline-flex" | "grid" | "inline-grid" | "border" | "rounded" => 0,
        _ if ["p-", "m-", "inset-", "gap-", "size-", "bg-gradient", "bg-linear"].iter().any(|key| {
            name.starts_with(key)
                && !name.starts_with("inset-x")
                && !name.starts_with("inset-y")
                && !name.starts_with("gap-x")
                && !name.starts_with("gap-y")
        }) =>
        {
            1
        }
        _ if name.starts_with("rounded-")
            && !["t", "r", "b", "l"].iter().any(|side| name["rounded-".len()..].starts_with(side)) =>
        {
            1
        }
        _ if ["px-", "py-", "mx-", "my-", "rounded-t-", "rounded-b-", "rounded-l-", "rounded-r-"]
            .iter()
            .any(|key| name.starts_with(key)) =>
        {
            2
        }
        _ => 3,
    }
}

fn has_class(value: &Value, name: &str) -> bool {
    let given = value["attrs"]["class"].as_str().unwrap_or_default();
    given.split_whitespace().any(|class| class == name)
}

/// Whether it only changes how words look, and not how large they are or what is around them.
fn has_only_ink(look: &Look) -> bool {
    use hub_protocol::design::{Fill, Paint, Type};
    let Node { paint, text, .. } = &look.node;
    let rest = Paint { color: None, back: None, underline: false, ..paint.clone() };
    let words = Type { weight: None, italic: None, mono: None, even: None, ..text.clone() };
    rest == Paint::default() && words == Type::default() && matches!(paint.back, None | Some(Fill::Plain(_)))
}

fn children(value: &Value) -> &[Value] {
    value["inside"].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// In a block, a box takes all the room there is. Its sides only share what is left when it may not be that wide, as with
/// `mx-auto max-w-md`. Boxes with a place of their own are as narrow as what is in them instead.
fn fill(node: &mut Node) {
    let place = &mut node.place;
    let sides = [1, 3].map(|side| place.margin[side] == Some(Length::Auto));
    let has_own_size = node.icon.is_some() || node.photo.is_some() || node.drawing.is_some();
    if sides == [false; 2] || place.width.is_some() || place.floats || has_own_size {
        return;
    }
    if place.most[0].is_some() {
        place.width = Some(Length::Share(Amount::Always(1.)));
    } else {
        for side in [1, 3].into_iter().zip(sides).filter_map(|(side, is_auto)| is_auto.then_some(side)) {
            place.margin[side] = None;
        }
    }
}

/// Every space, tab and new line is one space, as in HTML. One that does not break a line stays.
fn squeezed(text: &str) -> String {
    let mut told = String::with_capacity(text.len());
    for letter in text.chars() {
        let is_space = matches!(letter, ' ' | '\n' | '\t' | '\r');
        if !is_space {
            told.push(letter);
        } else if !told.ends_with(' ') {
            told.push(' ');
        }
    }
    told
}

fn words_of(inside: &[Value]) -> String {
    let all: String = inside.iter().filter_map(Value::as_str).collect();
    squeezed(&all).trim().to_owned()
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 60 { format!("{}…", text.chars().take(60).collect::<String>()) } else { text }
}

/// Puts words, and boxes that stand among them, into one line that wraps.
fn lined_up(pieces: Vec<Piece>, from: Inherited) -> Option<Placed> {
    let mut layer = 0;
    let mut line: Vec<Node> = Vec::new();
    let mut words: Vec<Span> = Vec::new();
    let mut has_space = false;
    let close = |words: &mut Vec<Span>, line: &mut Vec<Node>, has_space: &mut bool| {
        let spans = std::mem::take(words);
        let starts = spans.first().is_some_and(|span| span.text.starts_with(' '));
        let ends = spans.last().is_some_and(|span| span.text.ends_with(' '));
        *has_space |= starts || ends;
        line.extend(told(spans));
    };
    for piece in pieces {
        match piece {
            Piece::Words(more) => words.extend(more),
            Piece::Box(placed) => {
                close(&mut words, &mut line, &mut has_space);
                layer = placed.layer;
                line.push(placed.node);
            }
        }
    }
    close(&mut words, &mut line, &mut has_space);
    if let [only] = &mut line[..]
        && (!only.words.is_empty() || only.place.floats || from.align == Align::Start)
    {
        if only.words.is_empty() {
            only.place.own = only.place.own.or(Some(Align::Start));
        }
        return line.pop().map(|node| Placed { node, layer });
    }
    if line.is_empty() {
        return None;
    }
    let mut node = Node { inside: line, ..Node::default() };
    let place = &mut node.place;
    (place.order, place.wrap) = (Order::Right, true);
    // Words of different sizes stand on the same line. A box, such as a badge, is in the middle of it.
    let has_boxes = node.inside.iter().any(|one| !is_only_words(one));
    place.items = Some(if has_boxes { Align::Center } else { Align::Baseline });
    place.justify = (from.align != Align::Start).then_some(from.align);
    if has_space {
        place.gap = [(from.size * 0.28).round(), 0.];
    }
    Some(node.into())
}

fn is_only_words(node: &Node) -> bool {
    let has_words = !node.words.is_empty() || !node.inside.is_empty() && node.inside.iter().all(is_only_words);
    has_words && node.paint.back.is_none() && node.paint.border == [0.; 4] && node.place.padding == [0.; 4]
}

/// Words without the spaces around them. None if nothing is left.
fn told(mut spans: Vec<Span>) -> Option<Node> {
    let mut after_space = true;
    for span in &mut spans {
        // Two spaces next to each other in different spans are one, too.
        if after_space && span.live.is_none() {
            span.text = span.text.trim_start_matches(' ').to_owned();
        }
        if !span.text.is_empty() {
            after_space = span.text.ends_with([' ', '\n']);
        }
    }
    while let Some(last) = spans.last_mut() {
        if last.live.is_none() {
            last.text.truncate(last.text.trim_end_matches([' ', '\n']).len());
        }
        if !last.text.is_empty() {
            break;
        }
        spans.pop();
    }
    spans.retain(|span| !span.text.is_empty());
    spans.iter_mut().filter(|span| span.live.is_none()).for_each(|span| keep_units(&mut span.text));
    (!spans.is_empty()).then(|| Node { words: spans, ..Node::default() })
}

/// A number and its unit are never on two lines, such as `2 min` or `13 891 kr`.
fn keep_units(text: &mut String) {
    const LONGEST_UNIT: usize = 4;
    let is_unit = |rest: &str| {
        let letters = rest.chars().take_while(|letter| !matches!(letter, ' ' | '.' | ',' | ')' | '/' | '\n')).count();
        (1..=LONGEST_UNIT).contains(&letters)
    };
    let mut before = ' ';
    let found: Vec<_> = text
        .char_indices()
        .filter(|(at, letter)| {
            let is_between = *letter == ' ' && before.is_ascii_digit() && is_unit(&text[at + 1..]);
            before = *letter;
            is_between
        })
        .map(|(at, _)| at)
        .collect();
    for at in found.into_iter().rev() {
        text.replace_range(at..=at, "\u{a0}");
    }
}

/// Puts a dot or a number in front of each.
fn marked(nodes: &mut Vec<Node>, marker: Marker) {
    for (index, node) in std::mem::take(nodes).into_iter().enumerate() {
        let text = match marker {
            Marker::Dot => "•".to_owned(),
            Marker::Number => format!("{}.", index + 1),
        };
        let mut mark = Node { words: vec![Span { text, ..Span::default() }], ..Node::default() };
        mark.place.shrink = Some(0.);
        mark.paint.color = Some(Ink::role(Role::Quiet));
        let mut line = Node { inside: vec![mark, node], ..Node::default() };
        (line.place.order, line.place.gap) = (Order::Right, [8., 0.]);
        nodes.push(line);
    }
}

/// Says to the things in a box what the box says about them.
fn arrange(look: &mut Look, nodes: &mut Vec<Node>) {
    let place = &mut look.node.place;
    let is_row = matches!(place.order, Order::Right | Order::Left);
    let [across, down] = look.space;
    if is_row && across > 0. {
        place.gap[0] = across;
    } else if !is_row && down > 0. {
        place.gap[1] = down;
    }
    let mut follows = false;
    for node in nodes.iter_mut().filter(|node| !node.place.floats) {
        if std::mem::replace(&mut follows, true) {
            let less = |points: f32| Some(Length::Points(Amount::Always(points)));
            if is_row && across < 0. {
                node.place.margin[3] = less(across);
            }
            if !is_row && down < 0. {
                node.place.margin[0] = less(down);
            }
            let [x, y] = look.divide;
            for (side, width) in [(3, x), (0, y)].into_iter().filter(|(_, width)| *width > 0.) {
                node.paint.border[side] = width;
                node.paint.border_color = node.paint.border_color.or(look.divide_color).or(Some(Ink::role(Role::Line)));
            }
        }
        if look.display == Display::Block && place.height.is_some() {
            // Below each other in a box that is too low, things go over its edge instead of being squeezed.
            node.place.shrink = node.place.shrink.or(Some(0.));
        }
    }
    if !look.tracks.is_empty() {
        in_tracks(look, nodes);
    }
}

/// Those behind the others first, and those in front of them last. Only what floats can lie on something else.
fn in_layers(mut placed: Vec<Placed>) -> Vec<Node> {
    placed.sort_by_key(|one| if one.node.place.floats { one.layer.signum() } else { 0 });
    placed.into_iter().map(|one| one.node).collect()
}

/// Columns that differ in how wide they are become rows, because an app only has grids whose columns are the same.
fn in_tracks(look: &mut Look, nodes: &mut Vec<Node>) {
    let tracks = std::mem::take(&mut look.tracks);
    let place = &mut look.node.place;
    let [across, down] = place.gap;
    let (items, count) = (place.items, tracks.len());
    let (floating, cells): (Vec<_>, Vec<_>) = std::mem::take(nodes).into_iter().partition(|node| node.place.floats);
    nodes.extend(floating);
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        let mut row = Node::default();
        (row.place.order, row.place.gap, row.place.items) = (Order::Right, [across, 0.], items);
        let mut column = 0;
        while column < count
            && let Some(cell) =
                cells.next_if(|cell| column == 0 || column + usize::from(cell.place.span[0].max(1)).min(count) <= count)
        {
            let span = usize::from(cell.place.span[0].max(1)).min(count - column);
            let mut frame = Node { inside: vec![cell], ..Node::default() };
            let (mut points, mut share) = (0., 0.);
            for track in &tracks[column..column + span] {
                match track {
                    Track::Points(width) => points += width,
                    Track::Share(part) => share += part,
                    Track::Auto => {}
                }
            }
            if share > 0. {
                (frame.place.grow, frame.place.basis) = (Some(share), Some(Length::Points(Amount::Always(points))));
            } else {
                frame.place.shrink = Some(0.);
                frame.place.width = (points > 0.).then_some(Length::Points(Amount::Always(points)));
            }
            row.inside.push(frame);
            column += span;
        }
        nodes.push(row);
    }
    (place.order, place.items, place.gap) = (Order::Down, None, [0., down]);
}

/// Moves something by a part of its own size, which is how people put it in the middle of a point.
fn moved(mut node: Node, shift: [Option<Length>; 2], doubts: &mut BTreeSet<String>) -> Node {
    let mut own = [0.; 2];
    for (axis, length) in shift.into_iter().enumerate() {
        match length {
            Some(Length::Points(Amount::Always(points))) => node.paint.moved[axis] = points,
            Some(Length::Share(Amount::Always(share))) => own[axis] = share,
            Some(_) => {
                doubts.insert("translate cannot change with the time. Use left or top".into());
            }
            None => {}
        }
    }
    if own == [0.; 2] {
        return node;
    }
    let is_middle = |share: f32| share == 0. || (share.abs() - 0.5).abs() < 0.01 || share.abs() == 1.;
    if !node.place.floats || !own.into_iter().all(is_middle) {
        doubts.insert(
            "translate-x-1/2 and the like only work on something absolute with left, right, top or bottom".into(),
        );
        return node;
    }
    // A point without any size at that place, with the thing on it.
    let mut point = Node::default();
    let place = &mut point.place;
    (place.floats, place.inset, place.order) = (true, node.place.inset, Order::Right);
    let nothing = Some(Length::Points(Amount::Always(0.)));
    let at = |share: f32, from_end: bool| match share {
        0. => {
            if from_end {
                Align::End
            } else {
                Align::Start
            }
        }
        share if share.abs() < 0.9 => Align::Center,
        share if share < 0. => Align::End,
        _ => Align::Start,
    };
    if own[0] != 0. {
        (place.width, place.justify) = (nothing, Some(at(own[0], false)));
    }
    if own[1] != 0. {
        (place.height, place.items) = (nothing, Some(at(own[1], false)));
    } else {
        place.items = Some(Align::Start);
    }
    (node.place.floats, node.place.inset, node.place.shrink) = (false, [None; 4], Some(0.));
    point.inside.push(node);
    point
}

/// Every design in what a program shows, turned into what the apps get. They are found in rows, grids and cards as well.
pub fn settle(parts: &mut Value, reader: &mut Reader) -> Read<()> {
    match parts {
        Value::Array(all) => all.iter_mut().try_for_each(|part| settle(part, reader)),
        Value::Object(part) if part.get("part").is_some_and(|name| name == "html") => {
            let mut inside = part.remove("inside").unwrap_or_default();
            settle(&mut inside, reader)?;
            let node = reader.read(inside.as_array().map(Vec::as_slice).unwrap_or_default())?;
            let Ok(Value::Object(mut told)) = serde_json::to_value(&node) else {
                return Err("A design is broken".into());
            };
            told.insert("part".into(), "design".into());
            *part = told;
            Ok(())
        }
        Value::Object(part) => {
            // Ready-made parts can be in an element, and designs in them again.
            part.get_mut("parts").map_or(Ok(()), |parts| settle(parts, reader))?;
            part.get_mut("inside").map_or(Ok(()), |inside| settle(inside, reader))
        }
        _ => Ok(()),
    }
}

/// Elements that somebody saved, such as `<boarding-pass from="CPH">`: their names and what they get.
pub fn own_elements<'v>(shown: &'v mut Value, found: &mut Vec<&'v mut Value>) {
    let is_own = |value: &Value| value["tag"].as_str().is_some_and(|tag| tag.contains('-') && !shapes::is_shape(tag));
    if is_own(shown) {
        found.push(shown);
        return;
    }
    match shown {
        Value::Array(all) => all.iter_mut().for_each(|one| own_elements(one, found)),
        Value::Object(all) => {
            for (name, value) in all.iter_mut() {
                if name == "parts" || name == "inside" {
                    own_elements(value, found);
                }
            }
        }
        _ => {}
    }
}

/// What a design is about, for when it cannot be drawn: every text that was handed to it.
pub fn plainly(name: &str, given: &Map<String, Value>) -> Value {
    fn collect(value: &Value, into: &mut Vec<String>) {
        match value {
            Value::String(text) if text.parse::<Uuid>().is_err() && !text.trim().is_empty() => into.push(text.clone()),
            Value::Number(number) => into.push(number.to_string()),
            Value::Array(all) => all.iter().for_each(|one| collect(one, into)),
            Value::Object(all) if !all.keys().any(|key| ACTS.contains(&key.as_str())) => {
                all.values().for_each(|one| collect(one, into));
            }
            _ => {}
        }
    }
    let mut words = Vec::new();
    given.iter().filter(|(name, _)| *name != "class").for_each(|(_, value)| collect(value, &mut words));
    let text = if words.is_empty() { name.replace('-', " ") } else { words.join(" · ") };
    serde_json::json!({ "tag": "p", "attrs": {}, "inside": [text] })
}

/// How something that a press does begins, as JSON.
const ACTS: &[&str] = &["run", "set", "form", "ask", "screen", "share", "link", "open"];
