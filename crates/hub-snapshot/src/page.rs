//! Writes designs as a page for `hub-page`. Every rule about colors and widths is the same as in the apps.

use std::fmt::Write;

use hub_design::{BODY, Measure, Rgba, Scheme, Surface, Use, has_even_digits, is_plain_icon};
use hub_emoji::{Emoji, find};
use hub_icons::Layer;
use hub_protocol::{
    design::{Align, Amount, Drawing, Fill, Ink, Length, Moves, Node, Order, Paint, Role, Span, Tone},
    screens::Part,
};
use jiff::Timestamp;

use crate::{FACES, SCALE, Shot, Shots, Side, drawn, ready_made};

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
    words: Words,
    in_row: bool,
    /// Whether there is something behind it already, so that a ready-made part needs no card of its own.
    on_card: bool,
}

/// How words look that say nothing about it themselves.
#[derive(Clone, Copy)]
struct Words {
    size: f32,
    weight: u16,
    /// All digits are as wide as each other.
    even: bool,
}

impl Words {
    fn inside(self, node: &Node) -> Self {
        let text = &node.text;
        Self {
            size: text.size.unwrap_or(self.size),
            weight: text.weight.unwrap_or(self.weight),
            even: text.even.unwrap_or(self.even),
        }
    }
}

/// Measures words in the fonts of the picture.
struct Ruler;

impl Measure for Ruler {
    type Words = Words;

    fn inside(&self, around: &Words, node: &Node) -> Words {
        around.inside(node)
    }

    fn width(&self, text: &str, span: &Span, words: &Words) -> f32 {
        let face = match span.weight.unwrap_or(words.weight) {
            0..500 => &FACES[0],
            500..600 => &FACES[1],
            _ => &FACES[2],
        };
        let wide = |letter: char| match face.glyph_index(letter).and_then(|glyph| face.glyph_hor_advance(glyph)) {
            Some(wide) => f32::from(wide) / f32::from(face.units_per_em()),
            // An emoji, or a letter of another font.
            None => 1.15,
        };
        (text.chars().map(wide).sum::<f32>() * words.size).ceil()
    }
}

struct Writer<'s> {
    scheme: &'s Scheme,
    /// How wide all of it is, in points.
    width: f32,
    now: Timestamp,
    /// None if it is only about the words in the designs, and nobody looks at it.
    ready: Option<Ready<'s>>,
    html: String,
    pictures: Vec<Vec<u8>>,
}

/// What is known about the parts that nobody has designed.
#[derive(Clone, Copy)]
pub struct Ready<'s> {
    /// What one shows, in words.
    pub outline: &'s dyn Fn(&Part) -> String,
    pub shots: &'s Shots,
    pub side: Side,
}

pub fn write(
    parts: &[Part],
    scheme: &Scheme,
    (width, edge): (f32, f32),
    now: Timestamp,
    ready: Option<Ready<'_>>,
) -> Page {
    let mut writer = Writer { scheme, width, now, ready, html: String::with_capacity(4096), pictures: vec![] };
    let _ = write!(
        writer.html,
        "<!doctype html><html><head><style>* {{ box-sizing: border-box; }} html, body {{ margin: 0; }}
         body {{ background: {}; color: {}; font: 400 {BODY}px/1.5 Inter; padding: {edge}px; }}
         div {{ position: relative; }}</style></head><body>
         <div style=\"display:flex;flex-direction:column;gap:12px;overflow:hidden\">",
        scheme.page,
        scheme.text.over(scheme.page),
    );
    let around = Around {
        on: Surface::theme(scheme.page),
        ink: Ink::role(Role::Text),
        words: Words { size: BODY, weight: 400, even: false },
        in_row: false,
        on_card: false,
    };
    parts.iter().for_each(|part| writer.part(part, &around));
    writer.html.push_str("</div></body></html>");
    Page { html: writer.html, pictures: writer.pictures }
}

impl Writer<'_> {
    fn part(&mut self, part: &Part, around: &Around) {
        match part {
            Part::Design(node) => self.node(node, around),
            Part::Row { parts } | Part::Card { parts, .. } if parts.iter().any(|part| has(part, &is_drawn)) => {
                let row = if matches!(part, Part::Row { .. }) { "flex-direction:row" } else { "flex-direction:column" };
                let _ = write!(self.html, "<div style=\"display:flex;{row};gap:12px\">");
                parts.iter().for_each(|part| self.part(part, around));
                self.html.push_str("</div>");
            }
            Part::Grid { parts, width } if parts.iter().any(|part| has(part, &is_drawn)) => {
                let least = width.unwrap_or(210.).clamp(120., 600.);
                self.html.push_str("<div style=\"display:flex;flex-wrap:wrap;gap:16px\">");
                for part in parts {
                    let _ = write!(self.html, "<div style=\"flex:1 1 0;min-width:{least}px\">");
                    self.part(part, around);
                    self.html.push_str("</div>");
                }
                self.html.push_str("</div>");
            }
            Part::OnDevice(program)
                if let Some(shot) = self.ready.and_then(|ready| ready.shots.get(&(program.id.clone(), ready.side))) =>
            {
                self.shot(shot, around);
            }
            // The app decides how those look, and what they do when there is little room.
            _ if let Some(node) = ready_made::drawn(part, self.scheme.dark, around.on_card) => {
                self.html.push_str("<div data-apart style=\"display:flex;flex-direction:column;width:100%\">");
                self.node(&node, &Around { in_row: false, ..*around });
                self.html.push_str("</div>");
            }
            // The others look good by themselves, so it is enough to know where they are.
            _ => {
                let line = self.scheme.paint(Ink::role(Role::Line), Use::Line, &around.on);
                let quiet = self.scheme.paint(Ink::role(Role::Quiet), Use::Words, &around.on);
                let _ = write!(
                    self.html,
                    "<div data-apart style=\"border:1px dashed {line};border-radius:8px;padding:8px 12px;color:{quiet};\
                     font-size:12px;white-space:pre-wrap\">{}</div>",
                    self.ready.map(|ready| escaped((ready.outline)(part).trim())).unwrap_or_default()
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
            words: around.words.inside(node),
            in_row: matches!(node.place.order, Order::Right | Order::Left),
            on_card: true,
        };
        let mut look = String::new();
        self.placed(&mut look, node, around);
        self.painted(&mut look, paint, &around.on);
        typed(&mut look, node);
        let is_large = hub_design::is_large(inner.words.size, inner.words.weight);
        let use_ = if is_large || node.icon.is_some() { Use::LargeWords } else { Use::Words };
        let ink = self.scheme.paint(inner.ink, use_, &on);
        let _ = write!(look, "color:{ink};");
        let scrolls = if node.place.scrolls { " data-scrolls" } else { "" };
        let _ = write!(self.html, "<div{scrolls} style=\"{look}\">");
        match node {
            Node { words, .. } if !words.is_empty() => {
                words.iter().for_each(|span| self.span(span, &inner, use_));
            }
            Node { icon: Some(name), .. } => {
                let size = self.pixels(node, 16.);
                let is_turned = node.turned != 0. || node.moves == Some(Moves::Spin);
                let is_plain = is_plain_icon(&on, inner.ink, size / SCALE, is_turned);
                let layer = if is_plain { Layer::Shape } else { Layer::Colors };
                let svg = hub_icons::svg(name, size as u32, layer).unwrap_or_default();
                // Lines are drawn in black, and nothing in the painted ones is.
                let mut svg = svg.replace("\"#000\"", &format!("\"{ink}\""));
                if node.turned != 0. {
                    let (whole, middle, turned) = (size.trunc(), size.trunc() / 2., node.turned);
                    svg = format!(
                        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {whole} {whole}\">\
                         <g transform=\"rotate({turned} {middle} {middle})\">{svg}</g></svg>"
                    );
                }
                self.image(|| drawn(&svg, size), "width:100%;height:100%");
            }
            Node { photo: Some(_), .. } => {
                let _ = write!(
                    self.html,
                    "<div style=\"position:absolute;top:0;right:0;bottom:0;left:0;border-radius:inherit;\
                     background:linear-gradient(135deg,#8a9a86,#4d5a63)\"></div>"
                );
            }
            Node { drawing: Some(drawing), .. } => self.drawing(drawing, node, &inner),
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
        let gives_way = around.in_row && !place.floats && place.shrink != Some(0.) && place.least[0].is_none();
        let narrowest = gives_way.then(|| hub_design::least(node, &around.words, &Ruler)).flatten();
        let least = place.least[0].or(narrowest.map(|points| Length::Points(Amount::Always(points))));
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
        if has_even_digits(span, around.words.even, around.words.size, self.now) {
            look.push_str("font-variant-numeric:tabular-nums;");
        }
        if let Some(back) = span.back {
            let _ = write!(look, "background:{};", self.scheme.paint(back, Use::Back, &around.on));
        }
        let _ = write!(self.html, "<span style=\"{look}\">");
        let text = span.live.as_ref().map_or_else(|| span.text.clone(), |live| live.now(self.now).0);
        for (range, is_emoji) in hub_design::pieces(&text) {
            let mut rest = &text[range];
            while is_emoji && let Some((emoji, long)) = emoji_at(rest) {
                let size = around.words.size * 1.15;
                self.image(
                    || drawn(&hub_emoji::svg(emoji, (size * SCALE).ceil() as u32)?, (size * SCALE).ceil()),
                    &format!("width:{size}px;height:{size}px;vertical-align:-0.18em"),
                );
                rest = &rest[long..];
            }
            self.html.push_str(&escaped(rest));
        }
        self.html.push_str("</span>");
    }

    /// How many pixels the longer side of a drawing has. One that is made for another size gets rough when it is made
    /// smaller.
    fn pixels(&self, node: &Node, usual: f32) -> f32 {
        let fixed = [node.place.width, node.place.height].into_iter().filter_map(|length| match length {
            Some(Length::Points(points)) => Some(points.at(self.now)),
            _ => None,
        });
        (fixed.reduce(f32::max).unwrap_or(usual).max(1.) * SCALE).ceil()
    }

    fn drawing(&mut self, drawing: &Drawing, node: &Node, around: &Around) {
        if self.ready.is_none() {
            return;
        }
        let same = self.scheme.paint(around.ink, Use::Shape, &around.on);
        let place = hub_design::Around { scheme: self.scheme, on: &around.on, ink: same, font: "Inter", pointed: None };
        let [_, _, width, height] = drawing.view;
        let svg = hub_design::svg(drawing, Some([width, height]), self.now, node.turned, &place).svg;
        let fit = if drawing.stretch { "fill" } else { "contain" };
        let size = self.pixels(node, self.width);
        self.image(
            || drawn(&svg, size),
            &format!("position:absolute;top:0;left:0;width:100%;height:100%;object-fit:{fit}"),
        );
    }

    fn shot(&mut self, shot: &Shot, around: &Around) {
        let line = self.scheme.paint(Ink::role(Role::Line), Use::Line, &around.on);
        let _ = write!(
            self.html,
            "<div data-apart style=\"width:100%;height:{}px;border:1px solid {line};border-radius:12px;overflow:hidden\">\
             <img src=\"picture:{}\" style=\"width:100%;height:100%;object-fit:contain\"></div>",
            shot.height,
            self.pictures.len()
        );
        self.pictures.push(shot.png.clone());
    }

    fn image(&mut self, draw: impl FnOnce() -> Option<Vec<u8>>, look: &str) {
        if self.ready.is_none() {
            let _ = write!(self.html, "<span style=\"display:inline-block;{look}\"></span>");
        } else if let Some(png) = draw() {
            let _ = write!(self.html, "<img src=\"picture:{}\" style=\"{look}\">", self.pictures.len());
            self.pictures.push(png);
        }
    }
}

/// Whether it is one of those, or has one of them in it.
pub fn has(part: &Part, which: &dyn Fn(&Part) -> bool) -> bool {
    match part {
        part if which(part) => true,
        Part::Row { parts } | Part::Grid { parts, .. } | Part::Card { parts, .. } => {
            parts.iter().any(|part| has(part, which))
        }
        _ => false,
    }
}

/// What is drawn as it looks, and not only as a box.
fn is_drawn(part: &Part) -> bool {
    matches!(part, Part::Design(_) | Part::OnDevice(_))
}

/// How wide a story is, in points.
pub const STORY: f32 = 960.;

/// Pictures in rows of two, with a line above each.
pub fn story(shots: &[(String, Shot)], scheme: &Scheme, edge: f32) -> Page {
    let mut html = format!(
        "<!doctype html><html><head><style>* {{ box-sizing: border-box; }} html, body {{ margin: 0; }}
         body {{ background: {}; color: {}; font: 400 13px/1.5 Inter; padding: {edge}px; }}
         img {{ width: 100%; display: block; border: 1px solid {}; border-radius: 12px; }}</style></head><body>
         <div style=\"display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:16px\">",
        scheme.page,
        scheme.text.over(scheme.page),
        scheme.line.over(scheme.page),
    );
    let mut pictures = Vec::with_capacity(shots.len());
    for (number, (words, shot)) in shots.iter().enumerate() {
        let _ = write!(html, "<div><div>{}. {}</div><img src=\"picture:{number}\"></div>", number + 1, escaped(words));
        pictures.push(shot.png.clone());
    }
    html.push_str("</div></body></html>");
    Page { html, pictures }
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
