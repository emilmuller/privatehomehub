//! The properties of CSS, for what no class says.

use hub_protocol::design::{Align, Amount, Fill, Ink, Length, Order, Place, Shadow};

use crate::{
    classes::align,
    look::{Case, Direction, Display, Leading, Look, Track},
    values::{angle, call, color, length, points, share, split, stops},
};

/// Reads `width: 40%; color: red`. Returns what nobody understood.
pub fn style(look: &mut Look, text: &str) -> Vec<String> {
    let mut unknown = Vec::new();
    for one in split(text, |letter| letter == ';') {
        let is_known = one.split_once(':').is_some_and(|(name, value)| property(look, name.trim(), value.trim()));
        if !is_known {
            unknown.push(one.to_owned());
        }
    }
    unknown
}

pub fn property(look: &mut Look, name: &str, value: &str) -> bool {
    let value = value.trim().trim_end_matches("!important").trim();
    set(look, name, value).is_some()
}

fn set(look: &mut Look, name: &str, value: &str) -> Option<()> {
    let node = &mut look.node;
    let (place, paint, text) = (&mut node.place, &mut node.paint, &mut node.text);
    let size = || match value {
        "fit-content" | "min-content" | "max-content" | "none" => Some(None),
        _ => length(value).map(Some),
    };
    match name {
        "width" | "inline-size" => place.width = size()?,
        "height" | "block-size" => place.height = size()?,
        "min-width" => place.least[0] = size()?,
        "min-height" => place.least[1] = size()?,
        "max-width" => place.most[0] = size()?,
        "max-height" => place.most[1] = size()?,
        "aspect-ratio" => place.ratio = Some(ratio(value)?),
        "top" => place.inset[0] = size()?,
        "right" => place.inset[1] = size()?,
        "bottom" => place.inset[2] = size()?,
        "left" => place.inset[3] = size()?,
        "inset" => place.inset = four(value, length)?.map(Some),
        "position" => match value {
            "absolute" | "fixed" => place.floats = true,
            "relative" | "static" | "sticky" => place.floats = false,
            _ => return None,
        },
        "padding" => place.padding = four(value, points)?,
        "padding-top" => place.padding[0] = points(value)?,
        "padding-right" => place.padding[1] = points(value)?,
        "padding-bottom" => place.padding[2] = points(value)?,
        "padding-left" => place.padding[3] = points(value)?,
        "margin" => place.margin = four(value, length)?.map(Some),
        "margin-top" => place.margin[0] = size()?,
        "margin-right" => place.margin[1] = size()?,
        "margin-bottom" => place.margin[2] = size()?,
        "margin-left" => place.margin[3] = size()?,
        "display" => match value {
            "flex" | "inline-flex" => {
                look.display = Display::Flex;
                place.order = Order::Right;
            }
            "grid" => {
                look.display = Display::Flex;
                if !matches!(place.order, Order::Grid(_) | Order::Fit(_)) {
                    place.order = Order::Down;
                }
            }
            "none" => look.display = Display::None,
            "inline-block" => look.display = Display::InlineBlock,
            "block" | "inline" => {}
            _ => return None,
        },
        "flex-direction" => {
            look.display = Display::Flex;
            place.order = match value {
                "row" => Order::Right,
                "row-reverse" => Order::Left,
                "column" => Order::Down,
                "column-reverse" => Order::Up,
                _ => return None,
            };
        }
        "flex-wrap" => place.wrap = value == "wrap",
        "flex" => flex(place, value)?,
        "flex-grow" => place.grow = Some(value.parse().ok()?),
        "flex-shrink" => place.shrink = Some(value.parse().ok()?),
        "flex-basis" => place.basis = size()?,
        "align-items" => place.items = Some(align(value)?),
        "align-self" | "justify-self" => place.own = Some(align(value)?),
        "justify-content" => place.justify = Some(align(value)?),
        "place-items" | "place-content" => (place.items, place.justify) = (Some(align(value)?), Some(align(value)?)),
        "gap" | "grid-gap" => {
            let all = split(value, char::is_whitespace);
            let rows = points(all.first()?)?;
            place.gap = [all.get(1).map_or(Some(rows), |columns| points(columns))?, rows];
        }
        "column-gap" => place.gap[0] = points(value)?,
        "row-gap" => place.gap[1] = points(value)?,
        "grid-template-columns" => {
            look.display = Display::Flex;
            (place.order, look.tracks) = columns(value)?;
        }
        "grid-column" => place.span[0] = span(value)?,
        "grid-row" => place.span[1] = span(value)?,
        "overflow" | "overflow-x" | "overflow-y" => match value {
            "hidden" | "clip" => place.cuts = true,
            "visible" => {}
            "auto" | "scroll" if name == "overflow-x" => place.scrolls = true,
            _ => return None,
        },
        "z-index" => look.layer = value.parse().ok()?,

        "background" | "background-color" | "background-image" => {
            paint.back = Some(if value.contains("gradient(") { gradient(value)? } else { Fill::Plain(color(value)?) });
        }
        "color" => paint.color = Some(color(value)?),
        "opacity" => paint.opacity = Some(value.parse().ok()?),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sides = crate::classes::sides(name.strip_prefix("border-").and_then(|side| side.chars().next()));
            let mut width = 1.;
            for part in split(value, char::is_whitespace) {
                match part {
                    "solid" => {}
                    "dashed" | "dotted" => paint.dashed = true,
                    "none" => width = 0.,
                    _ => match points(part) {
                        Some(points) => width = points,
                        None => paint.border_color = Some(color(part)?),
                    },
                }
            }
            sides.into_iter().for_each(|side| paint.border[side] = width);
        }
        "border-width" => paint.border = four(value, points)?,
        "border-color" => paint.border_color = Some(color(value)?),
        "border-style" => paint.dashed = matches!(value, "dashed" | "dotted"),
        "border-radius" => {
            let radius = |text: &str| match length(text)? {
                Length::Points(Amount::Always(points)) => Some(points),
                Length::Share(_) => Some(9999.),
                _ => None,
            };
            paint.radius = four(value, radius)?;
        }
        "box-shadow" => paint.shadows = if value == "none" { vec![] } else { shadows(value)? },
        "filter" => {
            let (name, inside) = call(value)?;
            paint.blur = Some((name == "blur").then(|| points(inside)).flatten()?);
        }
        "transform" => {
            for one in split(value, char::is_whitespace) {
                let (name, inside) = call(one)?;
                let given = split(inside, |letter| letter == ',');
                match name {
                    "translate" => {
                        look.shift[0] = Some(length(given.first()?)?);
                        look.shift[1] = given.get(1).and_then(|down| length(down));
                    }
                    "translateX" => look.shift[0] = Some(length(inside)?),
                    "translateY" => look.shift[1] = Some(length(inside)?),
                    "rotate" => node.turned = angle(inside)?,
                    _ => return None,
                }
            }
        }

        "font-size" => {
            text.size = Some(points(value)?.clamp(crate::SMALLEST, 200.));
            text.line = None;
        }
        "font-weight" => {
            text.weight = Some(match value {
                "bold" => 700,
                "normal" => 400,
                _ => value.parse().ok()?,
            });
        }
        "font-style" => text.italic = Some(value != "normal"),
        "font-family" => text.mono = value.contains("mono").then_some(true),
        "font-variant-numeric" => text.even = Some(value.contains("tabular")),
        "line-height" => {
            look.leading = Some(match value.parse::<f32>() {
                Ok(times) => Leading::Times(times),
                Err(_) => Leading::Points(points(value)?),
            });
        }
        "text-align" => {
            text.align = Some(align(value).filter(|side| matches!(side, Align::Start | Align::Center | Align::End))?)
        }
        "text-transform" => {
            look.case = Some(match value {
                "uppercase" => Case::Upper,
                "lowercase" => Case::Lower,
                "capitalize" => Case::Title,
                _ => Case::AsIs,
            });
        }
        "text-decoration" => paint.underline = value.contains("underline"),
        "white-space" => text.whole = Some(value.starts_with("nowrap") || value == "pre"),
        "fill" => look.fill = Some(color(value)?),
        "stroke" => look.stroke = Some(color(value)?),
        "stroke-width" => look.stroke_width = Some(points(value)?),
        // An app has its own way with these.
        "transition"
        | "cursor"
        | "letter-spacing"
        | "font-feature-settings"
        | "backdrop-filter"
        | "user-select"
        | "box-sizing"
        | "transform-origin"
        | "will-change"
        | "text-shadow"
        | "pointer-events"
        | "vertical-align"
        | "-webkit-font-smoothing"
        | "text-overflow"
        | "object-fit"
        | "list-style"
        | "align-content"
        | "outline"
        | "background-size"
        | "background-position" => {}
        _ => return None,
    }
    Some(())
}

/// One to four values, as CSS spreads them around a box: top, right, bottom, left.
fn four<T: Copy>(text: &str, read: impl Fn(&str) -> Option<T>) -> Option<[T; 4]> {
    let all = split(text, char::is_whitespace).into_iter().map(read).collect::<Option<Vec<T>>>()?;
    Some(match all[..] {
        [all] => [all; 4],
        [y, x] => [y, x, y, x],
        [top, x, bottom] => [top, x, bottom, x],
        [top, right, bottom, left] => [top, right, bottom, left],
        _ => return None,
    })
}

pub fn ratio(text: &str) -> Option<f32> {
    let (width, height) = text.split_once('/').unwrap_or((text, "1"));
    let ratio = width.trim().parse::<f32>().ok()? / height.trim().parse::<f32>().ok()?;
    (ratio.is_finite() && ratio > 0.).then_some(ratio)
}

pub fn flex(place: &mut Place, text: &str) -> Option<()> {
    let zero = Length::Points(Amount::Always(0.));
    match split(text, char::is_whitespace)[..] {
        ["none"] => (place.grow, place.shrink) = (Some(0.), Some(0.)),
        ["auto"] => (place.grow, place.shrink) = (Some(1.), Some(1.)),
        [grow] => (place.grow, place.shrink, place.basis) = (Some(grow.parse().ok()?), Some(1.), Some(zero)),
        [grow, shrink, ref rest @ ..] => {
            (place.grow, place.shrink) = (Some(grow.parse().ok()?), Some(shrink.parse().ok()?));
            place.basis = match rest {
                [] => Some(zero),
                [basis, ..] => Some(length(basis)?).filter(|basis| *basis != Length::Auto),
            };
        }
        [] => return None,
    }
    Some(())
}

fn span(text: &str) -> Option<u16> {
    let text = text.trim();
    if text == "1 / -1" || text == "1/-1" {
        return Some(u16::MAX);
    }
    text.split('/').find_map(|part| part.trim().strip_prefix("span ")?.trim().parse().ok())
}

/// The columns of a grid: how many equal ones, or how wide each of them is if they differ.
pub fn columns(text: &str) -> Option<(Order, Vec<Track>)> {
    let track = |text: &str| -> Option<Track> {
        if let Some(share) = text.strip_suffix("fr") {
            return share.parse().ok().map(Track::Share);
        }
        if let Some(("minmax", inside)) = call(text) {
            // The larger one says how it grows.
            let most = split(inside, |letter| letter == ',').last().copied()?;
            return Some(
                most.strip_suffix("fr").and_then(|share| share.parse().ok()).map_or(Track::Auto, Track::Share),
            );
        }
        match text {
            "auto" | "max-content" | "min-content" | "fit-content" => Some(Track::Auto),
            _ => match length(text)? {
                Length::Points(Amount::Always(points)) => Some(Track::Points(points)),
                Length::Share(Amount::Always(share)) => Some(Track::Share(share * 10.)),
                _ => None,
            },
        }
    };
    let mut tracks = Vec::new();
    for one in split(text, char::is_whitespace) {
        let Some(("repeat", inside)) = call(one) else {
            tracks.push(track(one)?);
            continue;
        };
        let (count, rest) = inside.split_once(',')?;
        match count.trim() {
            "auto-fit" | "auto-fill" => {
                let least = split(call(rest).filter(|(name, _)| *name == "minmax")?.1, |letter| letter == ',');
                return Some((Order::Fit(points(least.first()?)?.clamp(24., 900.)), vec![]));
            }
            count => {
                let each = split(rest, char::is_whitespace).into_iter().map(track).collect::<Option<Vec<_>>>()?;
                let count: usize = count.parse().ok().filter(|count| (1..=60).contains(count))?;
                (0..count).for_each(|_| tracks.extend(&each));
            }
        }
    }
    let count = u16::try_from(tracks.len()).ok().filter(|count| *count > 0)?;
    let is_even = tracks.iter().all(|track| *track == Track::Share(1.));
    Some((Order::Grid(count), if is_even { vec![] } else { tracks }))
}

pub fn position(text: &str) -> [f32; 2] {
    let mut at = [0.5; 2];
    let named = |word: &str| match word {
        "left" => Some((0, 0.)),
        "right" => Some((0, 1.)),
        "top" => Some((1, 0.)),
        "bottom" => Some((1, 1.)),
        _ => None,
    };
    let text = text.split_once("at ").map_or(text, |(_, rest)| rest);
    for (index, word) in split(text, char::is_whitespace).into_iter().take(2).enumerate() {
        match (named(word), share(word)) {
            (Some((axis, value)), _) => at[axis] = value,
            (None, Some(value)) => at[index] = value,
            _ => {}
        }
    }
    at
}

pub fn gradient(text: &str) -> Option<Fill> {
    // Several of them lie on each other. The last one is behind the others and goes to all edges.
    let layers = split(text, |letter| letter == ',');
    let (name, inside) = call(layers.last()?)?;
    let mut parts = split(inside, |letter| letter == ',');
    let name = name.trim_start_matches("repeating-");
    let first = *parts.first()?;
    let direction = match name {
        "linear-gradient" => match first.strip_prefix("to ") {
            Some(side) => {
                let has = |word| side.split_whitespace().any(|side| side == word);
                Direction::Line(match (has("top"), has("right"), has("bottom"), has("left")) {
                    (true, false, _, false) => 0.,
                    (true, true, ..) => 45.,
                    (false, true, false, _) => 90.,
                    (_, true, true, _) => 135.,
                    (_, false, true, false) => 180.,
                    (_, _, true, true) => 225.,
                    (true, _, _, true) => 315.,
                    _ => 270.,
                })
            }
            None => Direction::Line(angle(first).unwrap_or(180.)),
        },
        "radial-gradient" => Direction::Round(position(first)),
        "conic-gradient" => {
            let from = first.strip_prefix("from ").and_then(|rest| angle(rest.split_whitespace().next()?));
            Direction::Around(from.unwrap_or(0.))
        }
        _ => return None,
    };
    if color(split(first, char::is_whitespace).first()?).is_none() {
        parts.remove(0);
    }
    let place = |text: &str| share(text).or_else(|| angle(text).map(|angle| angle / 360.));
    let mut colors: Vec<(Ink, Option<f32>)> = Vec::new();
    for part in parts {
        let words = split(part, char::is_whitespace);
        let ink = color(words.first()?)?;
        colors.push((ink, words.get(1).and_then(|at| place(at))));
        // `red 0% 40%` is a stripe.
        if let Some(until) = words.get(2) {
            colors.push((ink, place(until)));
        }
    }
    let stops = stops(&colors);
    (stops.len() > 1).then_some(match direction {
        Direction::Line(angle) => Fill::Line { angle, stops },
        Direction::Round(at) => Fill::Round { at, stops },
        Direction::Around(angle) => Fill::Around { angle, stops },
    })
}

pub fn shadows(text: &str) -> Option<Vec<Shadow>> {
    let one = |text: &str| {
        let (mut numbers, mut ink, mut inside) = (Vec::new(), None, false);
        for part in split(text, char::is_whitespace) {
            match (part, points(part)) {
                ("inset", _) => inside = true,
                (_, Some(number)) => numbers.push(number),
                _ => ink = Some(color(part)?),
            }
        }
        let [right, down, rest @ ..] = &numbers[..] else { return None };
        let at = |index: usize| rest.get(index).copied().unwrap_or(0.);
        Some(Shadow { offset: [*right, *down], blur: at(0), spread: at(1), ink, inside })
    };
    split(text, |letter| letter == ',').into_iter().map(one).collect()
}
