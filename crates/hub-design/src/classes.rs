//! The classes of Tailwind, as far as an app can draw them.

use hub_protocol::design::{Align, Amount, Length, Moves, Order, Shadow};

use crate::{
    css,
    look::{Case, Direction, Display, Leading, Look, Marker, merge},
    values::{angle, color, length, negative, own, points, scaled, share, split},
};

/// Where something is among the things next to it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Turn {
    pub number: usize,
    pub is_last: bool,
}

/// What became of a class.
#[derive(Debug, PartialEq, Eq)]
pub enum Class {
    Done,
    /// There is nothing like it here.
    Unknown,
    /// It depends on how wide the window is.
    Width,
}

/// What makes no difference in an app, and nobody has to hear about: how things change is always the same there, and a
/// design is drawn for light and dark at once.
const QUIET: &[&str] = &[
    "transition",
    "duration",
    "ease",
    "delay",
    "cursor",
    "select",
    "will-change",
    "antialiased",
    "subpixel",
    "outline",
    "appearance",
    "pointer-events",
    "touch",
    "scroll",
    "snap",
    "isolate",
    "isolation",
    "tracking",
    "backdrop",
    "container",
    "not-sr-only",
    "box",
    "font-sans",
    "font-serif",
    "font-display",
    "text-balance",
    "text-pretty",
    "text-wrap",
    "break",
    "hyphens",
    "align",
    "origin",
    "object-center",
    "object-top",
    "object-bottom",
    "static",
    "relative",
    "visible",
    "block",
    "whitespace-normal",
    "whitespace-pre-line",
    "whitespace-pre-wrap",
    "ring-offset",
    "ring-inset",
    "grid-flow",
    "auto-rows",
    "auto-cols",
    "not-italic",
    "accent",
    "caret",
    "resize",
    "decoration",
    "underline-offset",
    "saturate",
    "brightness",
    "contrast",
    "drop-shadow",
    "bg-no-repeat",
    "bg-cover",
    "bg-center",
    "bg-clip-border",
    "bg-origin",
    "mix-blend",
    "transform",
    "transform-gpu",
    "perspective",
    "backface",
    "scale",
    "skew",
    "overscroll",
    "peer",
    "group/",
    "content",
    "table-auto",
    "table-fixed",
    "border-collapse",
    "border-spacing",
    "list-inside",
    "list-outside",
    "list-none",
    "lining-nums",
    "proportional-nums",
    "slashed-zero",
    "normal-nums",
    "diagonal-fractions",
    "stroke-linecap",
    "motion-safe",
    "grid-rows",
    "row-auto",
    "col-auto",
    "overflow-visible",
    "z-auto",
    "field-sizing",
    "color-scheme",
    "fill-none",
];

pub fn class(look: &mut Look, name: &str, turn: Turn) -> Class {
    let name = name.trim_matches('!');
    if let [first, rest @ ..] = &split(name, |letter| letter == ':')[..]
        && !rest.is_empty()
    {
        return variant(look, first, &name[first.len() + 1..], turn);
    }
    if let Some(property) = name.strip_prefix('[').and_then(|rest| rest.strip_suffix(']'))
        && let Some((property, value)) = property.split_once(':')
    {
        return known(css::property(look, property, &value.replace('_', " ")));
    }
    let done = word(look, name) || {
        let (is_negative, name) = match name.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, name),
        };
        pair(look, name, is_negative)
    };
    let is_quiet = || {
        let name = name.trim_start_matches('-');
        QUIET.iter().any(|quiet| {
            name.strip_prefix(quiet)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || quiet.ends_with('/'))
        })
    };
    known(done || is_quiet())
}

fn known(is_known: bool) -> Class {
    if is_known { Class::Done } else { Class::Unknown }
}

/// `hover:bg-blue-50` and the like.
fn variant(look: &mut Look, when: &str, class_: &str, turn: Turn) -> Class {
    let applies = match when {
        "first" => turn.number == 0,
        "last" => turn.is_last,
        "odd" => turn.number % 2 == 0,
        "even" => turn.number % 2 == 1,
        "not-first" => turn.number != 0,
        "not-last" => !turn.is_last,
        "sm" | "md" | "lg" | "xl" | "2xl" | "max-sm" | "max-md" | "max-lg" => return Class::Width,
        _ if when.starts_with('@') => return Class::Width,
        "hover" | "active" | "group-hover" => {
            let mut other = Look::default();
            let class = class(&mut other, class_, turn);
            other.finish();
            // Paint moves right away, and anything else would push what is around it.
            let paint = std::mem::take(&mut other.node.paint);
            let node = &mut look.node;
            merge(
                match when {
                    "hover" => &mut node.over,
                    "active" => &mut node.pressed,
                    _ => &mut node.over_group,
                },
                paint,
            );
            return class;
        }
        // The app takes care of these itself.
        "dark" | "light" | "focus" | "focus-visible" | "focus-within" | "disabled" | "print" | "motion-safe"
        | "motion-reduce" | "selection" | "placeholder" | "before" | "after" => return Class::Done,
        _ => return Class::Unknown,
    };
    if applies { class(look, class_, turn) } else { Class::Done }
}

/// Classes that are only a word.
fn word(look: &mut Look, name: &str) -> bool {
    let node = &mut look.node;
    let (place, paint, text) = (&mut node.place, &mut node.paint, &mut node.text);
    match name {
        "flex" | "inline-flex" => {
            look.display = Display::Flex;
            if place.order == Order::Down && !look.tracks.is_empty() || place.order == Order::Down {
                place.order = Order::Right;
            }
            if name == "inline-flex" {
                place.own.get_or_insert(Align::Start);
            }
        }
        "grid" | "inline-grid" => {
            look.display = Display::Flex;
            if !matches!(place.order, Order::Grid(_) | Order::Fit(_)) {
                place.order = Order::Down;
            }
        }
        "inline-block" => look.display = Display::InlineBlock,
        "inline" | "contents" => {}
        "hidden" | "sr-only" | "invisible" | "collapse" => look.display = Display::None,
        // `flex` may still come, and leaves these as they are.
        "flex-col" => (look.display, place.order) = (Display::Flex, Order::Down),
        "flex-col-reverse" => (look.display, place.order) = (Display::Flex, Order::Up),
        "flex-row" => (look.display, place.order) = (Display::Flex, Order::Right),
        "flex-row-reverse" => (look.display, place.order) = (Display::Flex, Order::Left),
        "flex-wrap" => place.wrap = true,
        "flex-nowrap" => place.wrap = false,
        "flex-1" => {
            (place.grow, place.shrink, place.basis) = (Some(1.), Some(1.), Some(Length::Points(Amount::Always(0.))))
        }
        "flex-auto" => (place.grow, place.shrink) = (Some(1.), Some(1.)),
        "flex-none" => (place.grow, place.shrink) = (Some(0.), Some(0.)),
        "flex-initial" => (place.grow, place.shrink) = (Some(0.), Some(1.)),
        "grow" | "flex-grow" => place.grow = Some(1.),
        "shrink" | "flex-shrink" => place.shrink = Some(1.),
        "absolute" | "fixed" => place.floats = true,
        "overflow-hidden" | "overflow-clip" | "overflow-x-hidden" | "overflow-y-hidden" => place.cuts = true,
        "overflow-x-auto" | "overflow-x-scroll" => place.scrolls = true,
        "aspect-square" => place.ratio = Some(1.),
        "aspect-video" => place.ratio = Some(16. / 9.),
        "place-items-center" => (place.items, place.justify) = (Some(Align::Center), Some(Align::Center)),
        "place-content-center" => (place.items, place.justify) = (Some(Align::Center), Some(Align::Center)),
        "group" => node.group = true,

        "border" => paint.border = [1.; 4],
        "border-solid" => paint.dashed = false,
        "border-dashed" | "border-dotted" => paint.dashed = true,
        "border-none" => paint.border = [0.; 4],
        "divide-dashed" => {}
        "rounded" => paint.radius = [4.; 4],
        "ring" => look.ring = Some(3.),
        "shadow" => paint.shadows = shadow("sm"),
        "blur" => paint.blur = Some(8.),
        "bg-clip-text" => look.through_words = true,
        "underline" => paint.underline = true,
        "no-underline" => paint.underline = false,

        "truncate" => (text.lines, text.whole) = (Some(1), Some(true)),
        "text-ellipsis" => text.lines = Some(1),
        "whitespace-nowrap" | "text-nowrap" | "whitespace-pre" => text.whole = Some(true),
        "italic" => text.italic = Some(true),
        "font-mono" => text.mono = Some(true),
        "tabular-nums" => text.even = Some(true),
        "uppercase" => look.case = Some(Case::Upper),
        "lowercase" => look.case = Some(Case::Lower),
        "capitalize" => look.case = Some(Case::Title),
        "normal-case" => look.case = Some(Case::AsIs),
        "text-left" | "text-start" => text.align = Some(Align::Start),
        "text-center" => text.align = Some(Align::Center),
        "text-right" | "text-end" => text.align = Some(Align::End),
        "list-disc" => look.marker = Some(Marker::Dot),
        "list-decimal" => look.marker = Some(Marker::Number),

        "object-cover" | "object-fill" => {
            if let Some(photo) = &mut node.photo {
                photo.whole = false;
            }
        }
        "object-contain" | "object-scale-down" => {
            if let Some(photo) = &mut node.photo {
                photo.whole = true;
            }
        }
        "animate-spin" => node.moves = Some(Moves::Spin),
        "animate-pulse" | "animate-ping" => node.moves = Some(Moves::Pulse),
        "animate-bounce" => node.moves = Some(Moves::Bounce),
        "animate-none" => node.moves = None,
        _ => return false,
    }
    true
}

/// The names that a value can follow, longer ones before those that they begin with.
const KEYS: &[&str] = &[
    "bg-gradient-to",
    "bg-linear-to",
    "bg-linear",
    "bg-radial",
    "bg-conic",
    "grid-cols",
    "col-span",
    "row-span",
    "col-start",
    "row-start",
    "col-end",
    "row-end",
    "line-clamp",
    "justify-items",
    "justify-self",
    "justify",
    "items",
    "content",
    "self",
    "min-w",
    "max-w",
    "min-h",
    "max-h",
    "gap-x",
    "gap-y",
    "gap",
    "space-x",
    "space-y",
    "divide-x",
    "divide-y",
    "divide",
    "inset-x",
    "inset-y",
    "inset",
    "top",
    "right",
    "bottom",
    "left",
    "start",
    "end",
    "translate-x",
    "translate-y",
    "translate",
    "border-t",
    "border-r",
    "border-b",
    "border-l",
    "border-x",
    "border-y",
    "border-s",
    "border-e",
    "border",
    "rounded-tl",
    "rounded-tr",
    "rounded-br",
    "rounded-bl",
    "rounded-t",
    "rounded-r",
    "rounded-b",
    "rounded-l",
    "rounded",
    "shadow",
    "ring",
    "opacity",
    "blur",
    "rotate",
    "aspect",
    "basis",
    "grow",
    "shrink",
    "flex",
    "size",
    "text",
    "font",
    "leading",
    "from",
    "via",
    "to",
    "fill",
    "stroke",
    "order",
    "bg",
    "px",
    "py",
    "pt",
    "pr",
    "pb",
    "pl",
    "ps",
    "pe",
    "mx",
    "my",
    "mt",
    "mr",
    "mb",
    "ml",
    "ms",
    "me",
    "p",
    "m",
    "w",
    "h",
    "z",
];

/// Classes with a value, such as `p-4` or `border-t`, which can also stand alone.
fn pair(look: &mut Look, name: &str, is_negative: bool) -> bool {
    let of = |key: &&&str| name.strip_prefix(**key).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
    // A name can begin with another one, such as `border-t` and `border`, so all of them get a chance.
    KEYS.iter().filter(of).any(|key| {
        let value = name[key.len()..].trim_start_matches('-');
        set(look, key, value, is_negative).is_some()
    })
}

fn set(look: &mut Look, key: &str, value: &str, is_negative: bool) -> Option<()> {
    let signed = |length: Length| if is_negative { negative(length) } else { length };
    let size = || scaled(value).map(signed);
    let plain = || match size()? {
        Length::Points(Amount::Always(points)) => Some(points),
        _ => None,
    };
    let node = &mut look.node;
    let (place, paint, text) = (&mut node.place, &mut node.paint, &mut node.text);
    match key {
        "p" | "px" | "py" | "pt" | "pr" | "pb" | "pl" | "ps" | "pe" => {
            let points = plain()?;
            sides(key[1..].chars().next()).into_iter().for_each(|side| place.padding[side] = points);
        }
        "m" | "mx" | "my" | "mt" | "mr" | "mb" | "ml" | "ms" | "me" => {
            let length = size()?;
            sides(key[1..].chars().next()).into_iter().for_each(|side| place.margin[side] = Some(length));
        }
        "inset" | "inset-x" | "inset-y" => {
            let length = size()?;
            sides(key.chars().nth(6)).into_iter().for_each(|side| place.inset[side] = Some(length));
        }
        "top" => place.inset[0] = Some(size()?),
        "right" | "end" => place.inset[1] = Some(size()?),
        "bottom" => place.inset[2] = Some(size()?),
        "left" | "start" => place.inset[3] = Some(size()?),
        "gap" => place.gap = [plain()?; 2],
        "gap-x" => place.gap[0] = plain()?,
        "gap-y" => place.gap[1] = plain()?,
        "space-x" => look.space[0] = plain()?,
        "space-y" => look.space[1] = plain()?,
        "translate-x" => look.shift[0] = Some(size()?),
        "translate-y" => look.shift[1] = Some(size()?),
        "translate" => look.shift = [Some(size()?); 2],

        "w" => place.width = width(value)?.map(signed),
        "h" => place.height = width(value)?.map(signed),
        "size" => (place.width, place.height) = (width(value)?, width(value)?),
        "min-w" => place.least[0] = width(value)?,
        "min-h" => place.least[1] = width(value)?,
        "max-w" => place.most[0] = width(value)?,
        "max-h" => place.most[1] = width(value)?,
        "aspect" => {
            let given = own(value).unwrap_or_else(|| value.to_owned());
            place.ratio = Some(css::ratio(&given)?);
        }
        "basis" => place.basis = width(value)?,
        "grow" => place.grow = Some(number(value).unwrap_or(1.)),
        "shrink" => place.shrink = Some(number(value).unwrap_or(1.)),
        "flex" => {
            let given = own(value).unwrap_or_else(|| value.to_owned());
            css::flex(place, &given)?;
        }
        "order" => {}

        "items" => place.items = Some(align(value)?),
        "justify" => place.justify = Some(align(value)?),
        "content" | "justify-items" => {
            align(value)?;
        }
        "self" | "justify-self" => place.own = if value == "auto" { None } else { Some(align(value)?) },

        "grid-cols" => {
            look.display = Display::Flex;
            match own(value) {
                Some(columns) => (place.order, look.tracks) = css::columns(&columns)?,
                None if value == "none" => place.order = Order::Grid(1),
                None => place.order = Order::Grid(value.parse().ok().filter(|count| (1..=60).contains(count))?),
            }
        }
        "col-span" => place.span[0] = if value == "full" { u16::MAX } else { value.parse().ok()? },
        "row-span" => place.span[1] = value.parse().ok()?,
        "col-start" | "row-start" | "col-end" | "row-end" => return None,

        "bg-gradient-to" | "bg-linear-to" => look.direction = Some(Direction::Line(toward(value)?)),
        "bg-linear" => {
            if let Some(whole) = own(value) {
                paint.back = Some(css::gradient(&format!("linear-gradient({whole})"))?);
            } else {
                look.direction = Some(Direction::Line(if is_negative { -angle(value)? } else { angle(value)? }));
            }
        }
        "bg-radial" => match own(value) {
            Some(whole) if whole.contains(',') => {
                paint.back = Some(css::gradient(&format!("radial-gradient({whole})"))?);
            }
            given => look.direction = Some(Direction::Round(given.map_or([0.5; 2], |at| css::position(&at)))),
        },
        "bg-conic" => look.direction = Some(Direction::Around(angle(value).unwrap_or(0.))),
        "from" | "via" | "to" => {
            let spot = &mut look.colors[["from", "via", "to"].iter().position(|name| *name == key)?];
            match share(value).filter(|_| value.ends_with('%')) {
                Some(at) => spot.1 = Some(at),
                None => spot.0 = Some(color(value)?),
            }
        }
        "bg" => {
            paint.back = Some(match own(value) {
                Some(given) if given.contains("gradient(") => css::gradient(&given)?,
                _ => hub_protocol::design::Fill::Plain(color(value)?),
            });
        }

        "border" | "border-t" | "border-r" | "border-b" | "border-l" | "border-x" | "border-y" | "border-s"
        | "border-e" => {
            let sides = sides(key.strip_prefix("border-").and_then(|side| side.chars().next()));
            match line(value) {
                Some(width) => sides.into_iter().for_each(|side| paint.border[side] = width),
                None => paint.border_color = Some(color(value)?),
            }
        }
        "divide-x" => look.divide[0] = line(value)?,
        "divide-y" => look.divide[1] = line(value)?,
        "divide" => look.divide_color = Some(color(value)?),
        "ring" => match line(value) {
            Some(width) => look.ring = Some(width),
            None => look.ring_color = Some(color(value)?),
        },
        _ if key.starts_with("rounded") => {
            let radius = radius(value)?;
            let corners: &[usize] = match key.strip_prefix("rounded-") {
                None => &[0, 1, 2, 3],
                Some("t") => &[0, 1],
                Some("r") => &[1, 2],
                Some("b") => &[2, 3],
                Some("l") => &[3, 0],
                Some("tl") => &[0],
                Some("tr") => &[1],
                Some("br") => &[2],
                _ => &[3],
            };
            corners.iter().for_each(|corner| paint.radius[*corner] = radius);
        }
        "shadow" => match value {
            "none" => paint.shadows.clear(),
            "2xs" | "xs" | "sm" | "md" | "lg" | "xl" | "2xl" | "inner" => paint.shadows = shadow(value),
            _ => match own(value) {
                Some(given) if color(&given).is_none() => paint.shadows = css::shadows(&given)?,
                _ => look.shadow_color = Some(color(value)?),
            },
        },
        "opacity" => {
            let given = own(value).unwrap_or_else(|| value.to_owned());
            let amount = given.parse::<Amount>().ok()?;
            paint.opacity = Some(match amount {
                Amount::Always(number) if given == value => Amount::Always((number / 100.).clamp(0., 1.)),
                other => other,
            });
        }
        "blur" => {
            let named = [
                ("none", 0.),
                ("xs", 4.),
                ("sm", 8.),
                ("md", 12.),
                ("lg", 16.),
                ("xl", 24.),
                ("2xl", 40.),
                ("3xl", 64.),
            ];
            let blur = match named.iter().find(|(name, _)| *name == value) {
                Some((_, blur)) => *blur,
                None => points(&own(value)?)?,
            };
            paint.blur = (blur > 0.).then_some(blur);
        }
        "rotate" => {
            let given = own(value).unwrap_or_else(|| value.to_owned());
            let turned = angle(&given)?;
            node.turned = if is_negative { -turned } else { turned };
        }

        "text" => {
            // `text-sm/6` is a size and how high a line is.
            let (name, high) = match own(value) {
                Some(_) => (value, None),
                None => value.split_once('/').map_or((value, None), |(name, high)| (name, Some(high))),
            };
            let named = [
                ("2xs", 12., 16.),
                ("xs", 12., 16.),
                ("sm", 14., 20.),
                ("base", 16., 24.),
                ("lg", 18., 28.),
                ("xl", 20., 28.),
                ("2xl", 24., 32.),
                ("3xl", 30., 36.),
                ("4xl", 36., 40.),
                ("5xl", 48., 48.),
                ("6xl", 60., 60.),
                ("7xl", 72., 72.),
                ("8xl", 96., 96.),
                ("9xl", 128., 128.),
            ];
            let size = named.iter().find(|(size, ..)| *size == name).map(|(_, size, line)| (*size, Some(*line)));
            let size = size.or_else(|| Some((points(&own(name)?)?, None)));
            match size {
                Some((size, line)) => {
                    text.size = Some(size.clamp(crate::SMALLEST, 200.));
                    text.line = match high {
                        Some(high) => points(&own(high).unwrap_or_default()).or_else(|| Some(number(high)? * 4.)),
                        None => line,
                    };
                }
                None => paint.color = Some(color(value)?),
            }
        }
        "font" => {
            let named = ["thin", "extralight", "light", "normal", "medium", "semibold", "bold", "extrabold", "black"];
            let weight = match named.iter().position(|name| *name == value) {
                Some(place) => (place as u16 + 1) * 100,
                None => own(value)?.parse().ok()?,
            };
            text.weight = Some(weight);
        }
        "leading" => {
            let named =
                [("none", 1.), ("tight", 1.25), ("snug", 1.375), ("normal", 1.5), ("relaxed", 1.625), ("loose", 2.)];
            look.leading = Some(match named.iter().find(|(name, _)| *name == value) {
                Some((_, times)) => Leading::Times(*times),
                None => match own(value) {
                    Some(given) => match given.parse::<f32>() {
                        Ok(times) => Leading::Times(times),
                        Err(_) => Leading::Points(points(&given)?),
                    },
                    None => Leading::Points(number(value)? * 4.),
                },
            });
        }
        "line-clamp" => text.lines = if value == "none" { None } else { Some(value.parse().ok()?) },
        "fill" => look.fill = Some(color(value)?),
        "stroke" => match value.parse::<f32>().ok().or_else(|| points(&own(value)?)) {
            Some(width) => look.stroke_width = Some(width),
            None => look.stroke = Some(color(value)?),
        },
        "z" => {
            let layer: i32 = own(value).unwrap_or_else(|| value.to_owned()).parse().ok()?;
            look.layer = if is_negative { -layer } else { layer };
        }
        _ => return None,
    }
    Some(())
}

/// Top, right, bottom and left, as far as a letter means them.
pub fn sides(letter: Option<char>) -> Vec<usize> {
    match letter {
        Some('x') => vec![1, 3],
        Some('y') => vec![0, 2],
        Some('t') => vec![0],
        Some('r' | 'e') => vec![1],
        Some('b') => vec![2],
        Some('l' | 's') => vec![3],
        _ => vec![0, 1, 2, 3],
    }
}

fn number(text: &str) -> Option<f32> {
    let given = own(text).unwrap_or_else(|| text.to_owned());
    given.parse().ok().filter(|number: &f32| number.is_finite())
}

/// How wide a line is. Nothing said means that there is one.
fn line(text: &str) -> Option<f32> {
    if text.is_empty() { Some(1.) } else { text.parse().ok().or_else(|| points(&own(text)?)) }
}

/// None inside means as large as what is in it.
fn width(text: &str) -> Option<Option<Length>> {
    let always = |points: f32| Some(Some(Length::Points(Amount::Always(points))));
    Some(match text {
        "fit" | "min" | "max" | "none" => None,
        "3xs" => return always(256.),
        "2xs" => return always(288.),
        "xs" => return always(320.),
        "sm" | "screen-sm" => return always(384.),
        "md" | "screen-md" => return always(448.),
        "lg" | "screen-lg" => return always(512.),
        "xl" | "screen-xl" => return always(576.),
        "2xl" => return always(672.),
        "3xl" => return always(768.),
        "4xl" | "5xl" | "6xl" | "7xl" => return always(896.),
        "prose" => return always(620.),
        _ => Some(scaled(text)?),
    })
}

fn radius(text: &str) -> Option<f32> {
    Some(match text {
        "" => 4.,
        "none" => 0.,
        "xs" => 2.,
        "sm" => 4.,
        "md" => 6.,
        "lg" => 8.,
        "xl" => 12.,
        "2xl" => 16.,
        "3xl" => 24.,
        "4xl" => 32.,
        "full" => 9999.,
        _ => match length(&own(text)?)? {
            Length::Points(Amount::Always(points)) => points,
            Length::Share(_) => 9999.,
            _ => return None,
        },
    })
}

pub fn align(text: &str) -> Option<Align> {
    Some(match text {
        "start" | "flex-start" | "left" => Align::Start,
        "center" => Align::Center,
        "end" | "flex-end" | "right" => Align::End,
        "stretch" | "normal" => Align::Stretch,
        "baseline" | "last baseline" | "baseline-last" => Align::Baseline,
        "between" | "space-between" => Align::Between,
        "around" | "space-around" => Align::Around,
        "evenly" | "space-evenly" => Align::Evenly,
        _ => return None,
    })
}

fn toward(text: &str) -> Option<f32> {
    Some(match text {
        "t" => 0.,
        "tr" => 45.,
        "r" => 90.,
        "br" => 135.,
        "b" => 180.,
        "bl" => 225.,
        "l" => 270.,
        "tl" => 315.,
        _ => return None,
    })
}

/// The shadows that Tailwind has names for. The theme says which color they have.
pub fn shadow(name: &str) -> Vec<Shadow> {
    let one = |down: f32, blur: f32, spread: f32| Shadow { offset: [0., down], blur, spread, ink: None, inside: false };
    match name {
        "2xs" | "xs" => vec![one(1., 2., 0.)],
        "sm" => vec![one(1., 3., 0.)],
        "md" => vec![one(4., 8., -1.)],
        "lg" => vec![one(8., 18., -3.)],
        "xl" => vec![one(16., 28., -5.)],
        "2xl" => vec![one(24., 48., -10.)],
        "inner" => vec![Shadow { inside: true, ..one(2., 4., 0.) }],
        _ => vec![],
    }
}
