//! Writes designs as a page for `hub-page`. Every rule about colors and widths is the same as in the apps.

use std::fmt::Write;

use hub_design::{Rgba, Scheme, Surface, Use};
use hub_emoji::{Emoji, find};
use hub_icons::Layer;
use hub_protocol::{
    design::{Align, Drawing, Fill, Ink, Length, Node, Order, Paint, Role, Span, Tone},
    screens::Part,
};
use jiff::Timestamp;

use crate::drawn;

/// The longer side of the pictures in it, in pixels.
const DRAWING: f32 = 1000.;
const ICON: f32 = 96.;

/// The longest emoji are families, with this many signs.
const LONGEST_EMOJI: usize = 12;

pub struct Page {
    pub html: String,
    /// It knows them as `picture:0`, `picture:1` and so on.
    pub pictures: Vec<Vec<u8>>,
}

/// What a box gives to what is in it.
#[derive(Clone, Copy)]
struct Around {
    on: Surface,
    ink: Ink,
    size: f32,
    weight: u16,
    in_row: bool,
}

struct Writer<'s> {
    scheme: &'s Scheme,
    now: Timestamp,
    outline: &'s dyn Fn(&Part) -> String,
    html: String,
    pictures: Vec<Vec<u8>>,
}

pub fn write(parts: &[Part], scheme: &Scheme, edge: f32, now: Timestamp, outline: &dyn Fn(&Part) -> String) -> Page {
    let mut writer = Writer { scheme, now, outline, html: String::with_capacity(4096), pictures: vec![] };
    let _ = write!(
        writer.html,
        "<!doctype html><html><head><style>* {{ box-sizing: border-box; }} html, body {{ margin: 0; }}
         body {{ background: {}; color: {}; font: 400 14px/1.5 Onest; padding: {edge}px; }}
         div {{ position: relative; }}</style></head><body>
         <div style=\"display:flex;flex-direction:column;gap:12px;overflow:hidden\">",
        scheme.page,
        scheme.text.over(scheme.page),
    );
    let around =
        Around { on: Surface::theme(scheme.page), ink: Ink::role(Role::Text), size: 14., weight: 400, in_row: false };
    parts.iter().for_each(|part| writer.part(part, &around));
    writer.html.push_str("</div></body></html>");
    Page { html: writer.html, pictures: writer.pictures }
}

impl Writer<'_> {
    fn part(&mut self, part: &Part, around: &Around) {
        match part {
            Part::Design(node) => self.node(node, around),
            Part::Row { parts } | Part::Card { parts, .. } if parts.iter().any(has_design) => {
                let row = if matches!(part, Part::Row { .. }) { "flex-direction:row" } else { "flex-direction:column" };
                let _ = write!(self.html, "<div style=\"display:flex;{row};gap:12px\">");
                parts.iter().for_each(|part| self.part(part, around));
                self.html.push_str("</div>");
            }
            // Those that are ready-made look good by themselves, so it is enough to know where they are.
            _ => {
                let line = self.scheme.paint(Ink::role(Role::Line), Use::Line, &around.on);
                let quiet = self.scheme.paint(Ink::role(Role::Quiet), Use::Words, &around.on);
                let _ = write!(
                    self.html,
                    "<div style=\"border:1px dashed {line};border-radius:8px;padding:8px 12px;color:{quiet};\
                     font-size:12px;white-space:pre-wrap\">{}</div>",
                    escaped((self.outline)(part).trim())
                );
            }
        }
    }

    fn node(&mut self, node: &Node, around: &Around) {
        let paint = &node.paint;
        let on = self.scheme.behind(paint, &around.on);
        let inner = Around {
            on,
            ink: inked(around.ink, paint.color),
            size: node.text.size.unwrap_or(around.size),
            weight: node.text.weight.unwrap_or(around.weight),
            in_row: matches!(node.place.order, Order::Right | Order::Left),
        };
        let mut look = String::new();
        self.placed(&mut look, node, around);
        self.painted(&mut look, paint, &around.on);
        typed(&mut look, node);
        let is_large = hub_design::is_large(inner.size, inner.weight);
        let use_ = if is_large || node.icon.is_some() { Use::LargeWords } else { Use::Words };
        let ink = self.scheme.paint(inner.ink, use_, &on);
        let _ = write!(look, "color:{ink};");
        let _ = write!(self.html, "<div style=\"{look}\">");
        match node {
            Node { words, .. } if !words.is_empty() => {
                words.iter().for_each(|span| self.span(span, &inner, use_));
            }
            Node { icon: Some(name), .. } => {
                let layer = if on.own { Layer::Shape } else { Layer::Colors(hub_icons::Lead::default()) };
                let svg = hub_icons::svg(name, ICON as u32, layer).unwrap_or_default();
                // Lines are drawn in black, and nothing in the painted ones is.
                let svg = svg.replace("\"#000\"", &format!("\"{ink}\""));
                self.image(drawn(&svg, ICON), "width:100%;height:100%");
            }
            Node { photo: Some(_), .. } => {
                let _ = write!(
                    self.html,
                    "<div style=\"position:absolute;top:0;right:0;bottom:0;left:0;border-radius:inherit;\
                     background:linear-gradient(135deg,#8a9a86,#4d5a63)\"></div>"
                );
            }
            Node { drawing: Some(drawing), .. } => self.drawing(drawing, node.turned, &inner),
            Node { part: Some(part), .. } => self.part(part, &inner),
            Node { inside, .. } => {
                let mut inner = inner;
                for child in inside {
                    self.node(child, &inner);
                    if hub_design::is_backdrop(child) {
                        inner.on = hub_design::after(self.scheme, child, &inner.on);
                    }
                }
            }
        }
        self.html.push_str("</div>");
    }

    fn placed(&mut self, look: &mut String, node: &Node, around: &Around) {
        let place = &node.place;
        let mut say = |name: &str, value: &str| {
            let _ = write!(look, "{name}:{value};");
        };
        let length = |length: Length| match length {
            Length::Auto => "auto".to_owned(),
            Length::Points(points) => format!("{}px", points.at(self.now)),
            Length::Share(share) => format!("{}%", share.at(self.now) * 100.),
        };
        if node.words.is_empty() {
            let columns = match place.order {
                Order::Grid(columns) => Some(format!("repeat({},minmax(0,1fr))", columns.max(1))),
                Order::Fit(least) => Some(format!("repeat(auto-fit,minmax(min({least}px,100%),1fr))")),
                _ => None,
            };
            let way = match place.order {
                Order::Up => "column-reverse",
                Order::Right => "row",
                Order::Left => "row-reverse",
                _ => "column",
            };
            match columns {
                Some(columns) => {
                    say("display", "grid");
                    say("grid-template-columns", &columns);
                }
                None => {
                    say("display", "flex");
                    say("flex-direction", way);
                }
            }
        }
        if place.wrap {
            say("flex-wrap", "wrap");
        }
        for (name, given) in
            [("align-items", place.items), ("justify-content", place.justify), ("align-self", place.own)]
        {
            if let Some(given) = given {
                say(name, aligned(given));
            }
        }
        say("gap", &format!("{}px {}px", place.gap[1], place.gap[0]));
        say("padding", &place.padding.map(|side| format!("{side}px")).join(" "));
        for (side, name) in ["top", "right", "bottom", "left"].into_iter().enumerate() {
            if let Some(given) = place.margin[side] {
                say(&format!("margin-{name}"), &length(given));
            }
            if let Some(given) = place.inset[side].filter(|_| place.floats) {
                say(name, &length(given));
            }
        }
        if place.floats {
            say("position", "absolute");
        }
        let gives_way = around.in_row && !place.floats && place.shrink != Some(0.) && hub_design::gives_way(node);
        let least = place.least[0].or(gives_way.then_some(Length::Share(hub_protocol::design::Amount::Always(0.))));
        let sizes = [
            ("width", place.width),
            ("height", place.height),
            ("min-width", least),
            ("min-height", place.least[1]),
            ("max-width", place.most[0]),
            ("max-height", place.most[1]),
            ("flex-basis", place.basis),
        ];
        for (name, given) in sizes {
            if let Some(given) = given {
                say(name, &length(given));
            }
        }
        let is_fixed = |length: Option<Length>| matches!(length, Some(Length::Points(_)));
        let keeps = around.in_row && is_fixed(place.width) && is_fixed(place.height);
        for (name, given) in [("flex-grow", place.grow), ("flex-shrink", place.shrink.or(keeps.then_some(0.)))] {
            if let Some(given) = given {
                say(name, &given.to_string());
            }
        }
        if let Some(ratio) = place.ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.) {
            say("aspect-ratio", &ratio.to_string());
        }
        match place.span[0] {
            0 => {}
            u16::MAX => say("grid-column", "1 / -1"),
            columns => say("grid-column", &format!("span {columns}")),
        }
        if place.span[1] > 1 {
            say("grid-row", &format!("span {}", place.span[1]));
        }
        if place.cuts || place.scrolls {
            say("overflow", "hidden");
        }
    }

    fn painted(&self, look: &mut String, paint: &Paint, behind: &Surface) {
        let back = |ink: Ink| self.scheme.paint(ink, Use::Back, behind);
        let casts = paint.shadows.iter().any(|shadow| !shadow.inside);
        let mut shadows = Vec::new();
        match &paint.back {
            // The page cannot make it soft, so it is where it belongs and as strong as it is there.
            Some(fill) if paint.blur.is_some() => {
                let blur = paint.blur.unwrap_or_default() * 2.;
                let color = self.scheme.stops(fill, behind).first().map(|(color, _)| *color);
                shadows.extend(color.map(|color| format!("0 0 {blur}px {color}")));
            }
            Some(Fill::Plain(ink)) => {
                let color = back(*ink);
                let color = if casts && !behind.unknown { color.over(behind.color) } else { color };
                let _ = write!(look, "background:{color};");
            }
            Some(fill) => {
                let stops = self.scheme.stops(fill, behind);
                let written = |around: bool| {
                    let one = |(color, at): &(Rgba, f32)| match around {
                        true => format!("{color} {}deg", at * 360.),
                        false => format!("{color} {}%", at * 100.),
                    };
                    stops.iter().map(one).collect::<Vec<_>>().join(",")
                };
                let _ = match fill {
                    Fill::Line { angle, .. } => {
                        write!(look, "background:linear-gradient({angle}deg,{});", written(false))
                    }
                    Fill::Round { at: [x, y], .. } => write!(
                        look,
                        "background:radial-gradient(farthest-corner at {}% {}%,{});",
                        x * 100.,
                        y * 100.,
                        written(false)
                    ),
                    Fill::Around { angle, .. } => {
                        write!(look, "background:conic-gradient(from {angle}deg,{});", written(true))
                    }
                    Fill::Plain(_) => Ok(()),
                };
            }
            None => {}
        }
        let is_card = paint.back == Some(Fill::Plain(Ink::role(Role::Card))) && !behind.own && !casts;
        let border = if is_card && paint.border == [0.; 4] { [1.; 4] } else { paint.border };
        if border != [0.; 4] {
            let edge = self.scheme.paint(paint.border_color.unwrap_or(Ink::role(Role::Line)), Use::Line, behind);
            let style = if paint.dashed { "dashed" } else { "solid" };
            let widths = border.map(|side| format!("{side}px")).join(" ");
            let _ = write!(look, "border-style:{style};border-width:{widths};border-color:{edge};");
        }
        if paint.radius != [0.; 4] {
            let _ = write!(look, "border-radius:{};", paint.radius.map(|radius| format!("{radius}px")).join(" "));
        }
        shadows.extend(paint.shadows.iter().map(|shadow| {
            let color = match shadow.ink {
                Some(ink) => self.scheme.paint(ink, Use::Line, behind),
                None => Rgba([0., 0., 0., if self.scheme.dark { 0.4 } else { 0.12 }]),
            };
            let [x, y] = shadow.offset;
            let inside = if shadow.inside { "inset " } else { "" };
            format!("{inside}{x}px {y}px {}px {}px {color}", shadow.blur, shadow.spread)
        }));
        if !shadows.is_empty() {
            let _ = write!(look, "box-shadow:{};", shadows.join(","));
        }
        if let Some(opacity) = paint.opacity {
            let _ = write!(look, "opacity:{};", opacity.at(self.now).clamp(0., 1.));
        }
        if paint.moved != [0.; 2] {
            let _ = write!(look, "transform:translate({}px,{}px);", paint.moved[0], paint.moved[1]);
        }
        if paint.underline {
            look.push_str("text-decoration:underline;");
        }
    }

    fn span(&mut self, span: &Span, around: &Around, use_: Use) {
        let back = span.back.map(Fill::Plain);
        let on = self.scheme.behind(&Paint { back, ..Paint::default() }, &around.on);
        let ink = self.scheme.paint(inked(around.ink, span.color), use_, &on);
        let mut look = format!("color:{ink};");
        let mut say = |is: bool, words: &str| look.push_str(if is { words } else { "" });
        say(span.italic, "font-style:italic;");
        say(span.underline, "text-decoration:underline;");
        say(span.strike, "text-decoration:line-through;");
        say(span.mono, "font-family:monospace;");
        if let Some(weight) = span.weight {
            let _ = write!(look, "font-weight:{weight};");
        }
        if let Some(back) = span.back {
            let _ = write!(look, "background:{};", self.scheme.paint(back, Use::Back, &around.on));
        }
        let _ = write!(self.html, "<span style=\"{look}\">");
        let text = span.live.as_ref().map_or_else(|| span.text.clone(), |live| live.now(self.now).0);
        for (range, is_emoji) in hub_design::pieces(&text) {
            let mut rest = &text[range];
            while is_emoji && let Some((emoji, long)) = emoji_at(rest) {
                let svg = hub_emoji::svg(emoji, ICON as u32).unwrap_or_default();
                let size = around.size * 1.15;
                self.image(drawn(&svg, ICON), &format!("width:{size}px;height:{size}px;vertical-align:-0.18em"));
                rest = &rest[long..];
            }
            self.html.push_str(&escaped(rest));
        }
        self.html.push_str("</span>");
    }

    fn drawing(&mut self, drawing: &Drawing, turned: f32, around: &Around) {
        let same = self.scheme.paint(around.ink, Use::Shape, &around.on);
        let ink = |ink: Ink, is_words: bool| {
            let color = match ink.tone {
                Tone::Same => same.faded(ink.opacity),
                _ => self.scheme.paint(ink, if is_words { Use::LargeWords } else { Use::Shape }, &around.on),
            };
            color.to_string()
        };
        let [_, _, width, height] = drawing.view;
        let svg = hub_design::svg(drawing, Some([width, height]), self.now, turned, &ink).svg;
        let fit = if drawing.stretch { "fill" } else { "contain" };
        self.image(
            drawn(&svg, DRAWING),
            &format!("position:absolute;top:0;left:0;width:100%;height:100%;object-fit:{fit}"),
        );
    }

    fn image(&mut self, png: Option<Vec<u8>>, look: &str) {
        if let Some(png) = png {
            let _ = write!(self.html, "<img src=\"picture:{}\" style=\"{look}\">", self.pictures.len());
            self.pictures.push(png);
        }
    }
}

fn has_design(part: &Part) -> bool {
    match part {
        Part::Design(_) => true,
        Part::Row { parts } | Part::Card { parts, .. } => parts.iter().any(has_design),
        _ => false,
    }
}

fn inked(around: Ink, given: Option<Ink>) -> Ink {
    match given {
        None => around,
        Some(Ink { tone: Tone::Same, opacity }) => Ink { opacity: around.opacity * opacity, ..around },
        Some(ink) => ink,
    }
}

fn aligned(align: Align) -> &'static str {
    match align {
        Align::Start => "flex-start",
        Align::Center => "center",
        Align::End => "flex-end",
        Align::Stretch => "stretch",
        Align::Baseline => "baseline",
        Align::Between => "space-between",
        Align::Around => "space-around",
        Align::Evenly => "space-evenly",
    }
}

/// How the words in it look.
fn typed(look: &mut String, node: &Node) {
    let text = &node.text;
    let line = text.line.or(text.size.map(|size| size * 1.5));
    let mut say = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            let _ = write!(look, "{name}:{value};");
        }
    };
    say("font-size", text.size.map(|size| format!("{size}px")));
    say("line-height", line.map(|line| format!("{line}px")));
    say("font-weight", text.weight.map(|weight| weight.to_string()));
    say("font-style", text.italic.map(|is| if is { "italic" } else { "normal" }.into()));
    say("font-family", text.mono.filter(|mono| *mono).map(|_| "monospace".into()));
    say("font-variant-numeric", text.even.filter(|even| *even).map(|_| "tabular-nums".into()));
    say(
        "text-align",
        text.align.map(|align| match align {
            Align::Center => "center".into(),
            Align::End => "right".into(),
            _ => "left".into(),
        }),
    );
    let is_one = text.lines == Some(1);
    say("white-space", (is_one || text.whole == Some(true)).then(|| "nowrap".into()));
    say("text-overflow", is_one.then(|| "ellipsis".into()));
    if let Some(lines) = text.lines {
        say("overflow", Some("hidden".into()));
        say("max-height", Some(format!("{}em", f32::from(lines) * line.zip(text.size).map_or(1.5, |(l, s)| l / s))));
    }
}

/// The emoji that a text begins with, and how long it is.
fn emoji_at(text: &str) -> Option<(&'static Emoji, usize)> {
    let ends: Vec<usize> = text.char_indices().map(|(at, letter)| at + letter.len_utf8()).take(LONGEST_EMOJI).collect();
    ends.into_iter().rev().find_map(|end| Some((find(&text[..end])?, end)))
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
