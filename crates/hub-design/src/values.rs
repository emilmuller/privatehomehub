//! Numbers, colors and moments, the way people write them in CSS and in the classes of Tailwind.

use hub_protocol::design::{Amount, During, Hue, Ink, Length, Role, Stop, Tone};
use jiff::{Timestamp, civil, tz::TimeZone};

/// What 1rem and 1em are, near enough.
const REM: f32 = 16.;

/// Splits at every `at` that is not between brackets.
pub fn split(text: &str, at: impl Fn(char) -> bool) -> Vec<&str> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0, 0_i32);
    for (index, letter) in text.char_indices() {
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth == 0 && at(letter) => {
                parts.push(&text[start..index]);
                start = index + letter.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts.into_iter().map(str::trim).filter(|part| !part.is_empty()).collect()
}

/// `rgb(1, 2, 3)` as `rgb` and what is between the brackets.
pub fn call(text: &str) -> Option<(&str, &str)> {
    let (name, rest) = text.trim().split_once('(')?;
    Some((name.trim(), rest.strip_suffix(')')?.trim()))
}

fn amount(text: &str, factor: f32) -> Option<Amount> {
    Some(match text.trim().parse().ok()? {
        Amount::Always(number) => Amount::Always(number * factor),
        Amount::During(d) => Amount::During(During { first: d.first * factor, last: d.last * factor, ..d }),
    })
}

/// Such as `12px`, `1.5rem`, `50%` or `auto`.
pub fn length(text: &str) -> Option<Length> {
    let text = text.trim();
    if text == "auto" {
        return Some(Length::Auto);
    }
    // The hub does not know how large the window is, and a design has only the room that it is given.
    for unit in ["%", "vw", "cqw", "dvw"] {
        if let Some(number) = text.strip_suffix(unit) {
            return amount(number, 0.01).map(Length::Share);
        }
    }
    let units = [("px", 1.), ("rem", REM), ("em", REM), ("pt", 4. / 3.), ("ch", 8.), ("", 1.)];
    units.iter().find_map(|(unit, factor)| amount(text.strip_suffix(unit)?, *factor)).map(Length::Points)
}

pub fn points(text: &str) -> Option<f32> {
    match length(text)? {
        Length::Points(Amount::Always(number)) => Some(number),
        _ => None,
    }
}

/// `50%` and `0.5` are the same.
pub fn share(text: &str) -> Option<f32> {
    let text = text.trim();
    let number = match text.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok()? / 100.,
        None => text.parse().ok()?,
    };
    number.is_finite().then_some(number)
}

pub fn angle(text: &str) -> Option<f32> {
    let text = text.trim();
    let units = [("deg", 1.), ("turn", 360.), ("rad", 57.295_78), ("", 1.)];
    units.iter().find_map(|(unit, factor)| Some(text.strip_suffix(unit)?.parse::<f32>().ok()? * factor))
}

/// A size on the scale of Tailwind, where 1 is 4 points: `4`, `px`, `1/2`, `full` or `[13px]`.
pub fn scaled(text: &str) -> Option<Length> {
    let always = |number: f32| Some(Length::Points(Amount::Always(number)));
    if let Some(own) = own(text) {
        return length(&own);
    }
    match text {
        "px" => return always(1.),
        "auto" => return Some(Length::Auto),
        "full" | "screen" | "dvw" | "svw" => return Some(Length::Share(Amount::Always(1.))),
        _ => {}
    }
    if let Some((part, whole)) = text.split_once('/') {
        let share = part.parse::<f32>().ok()? / whole.parse::<f32>().ok().filter(|whole| *whole > 0.)?;
        return Some(Length::Share(Amount::Always(share)));
    }
    text.parse::<f32>().ok().filter(|number| number.is_finite()).and_then(|number| always(number * 4.))
}

/// What is between the brackets of `[…]`, where `_` is a space.
pub fn own(text: &str) -> Option<String> {
    let inside = text.strip_prefix('[')?.strip_suffix(']')?;
    // The kind of value can be said first.
    let inside = ["length:", "color:", "percentage:", "image:", "number:"]
        .iter()
        .find_map(|kind| inside.strip_prefix(kind))
        .unwrap_or(inside);
    Some(inside.replace('_', " "))
}

pub fn negative(length: Length) -> Length {
    let turned = |amount: Amount| match amount {
        Amount::Always(number) => Amount::Always(-number),
        Amount::During(d) => Amount::During(During { first: -d.first, last: -d.last, ..d }),
    };
    match length {
        Length::Auto => Length::Auto,
        Length::Points(amount) => Length::Points(turned(amount)),
        Length::Share(amount) => Length::Share(turned(amount)),
    }
}

/// A color, however it is written.
pub fn color(text: &str) -> Option<Ink> {
    let text = text.trim();
    // `red-500/50`, but not the slash in `rgb(0 0 0 / 50%)`.
    if let [name, opacity] = split(text, |letter| letter == '/')[..] {
        let given = own(opacity).unwrap_or_else(|| opacity.to_owned());
        let opacity = if given.ends_with('%') || given == opacity {
            given.trim_end_matches('%').parse::<f32>().ok()? / 100.
        } else {
            given.parse().ok()?
        };
        let ink = color(name)?;
        return Some(Ink { opacity: (ink.opacity * opacity).clamp(0., 1.), ..ink });
    }
    if let Some(own) = own(text) {
        return color(&own);
    }
    let plain = |tone| Some(Ink { tone, opacity: 1. });
    if let Some(hex) = text.strip_prefix('#') {
        return hex_color(hex);
    }
    if let Some((name, inside)) = call(text) {
        return match name {
            "var" => color(split(inside, |l| l == ',').first()?.trim_start_matches("--").trim_start_matches("color-")),
            "rgb" | "rgba" | "hsl" | "hsla" => counted(name, inside),
            _ => None,
        };
    }
    let role = |role| plain(Tone::Role(role));
    match text {
        "currentColor" | "currentcolor" | "current" | "inherit" => return plain(Tone::Same),
        "transparent" | "none" => return Some(Ink { tone: Tone::Same, opacity: 0. }),
        // What the components that models know best call the colors of their theme.
        "foreground" | "card-foreground" | "popover-foreground" | "secondary-foreground" => return role(Role::Text),
        "muted-foreground" | "secondary-text" => return role(Role::Quiet),
        "background" | "surface" | "base" => return role(Role::Page),
        "popover" => return role(Role::Card),
        "muted" | "secondary" => return role(Role::Subtle),
        "primary" | "ring" | "brand" => return role(Role::Accent),
        "primary-foreground" | "accent-foreground" => return role(Role::OnAccent),
        "border" | "input" | "divider" => return role(Role::Line),
        "destructive" | "danger" | "error" => return role(Role::Critical),
        _ => {}
    }
    if let Some((family, shade)) = text.rsplit_once('-')
        && ["slate", "zinc", "neutral", "stone", "grey"].contains(&family)
    {
        return shade.parse().ok().and_then(|shade| plain(Tone::Hue(Hue::Gray, shade)));
    }
    if let Ok(ink) = text.parse::<Ink>() {
        return Some(ink);
    }
    let known = |hue, shade| plain(Tone::Hue(hue, shade));
    match text.to_ascii_lowercase().as_str() {
        "red" | "crimson" => known(Hue::Red, 500),
        "orange" | "darkorange" => known(Hue::Orange, 500),
        "gold" | "yellow" => known(Hue::Yellow, 400),
        "green" => known(Hue::Green, 600),
        "lime" => known(Hue::Lime, 500),
        "teal" => known(Hue::Teal, 600),
        "cyan" | "aqua" => known(Hue::Cyan, 400),
        "blue" => known(Hue::Blue, 600),
        "navy" => known(Hue::Blue, 950),
        "skyblue" | "lightblue" => known(Hue::Sky, 300),
        "purple" => known(Hue::Purple, 600),
        "violet" => known(Hue::Violet, 400),
        "pink" | "hotpink" => known(Hue::Pink, 400),
        "brown" | "saddlebrown" => plain(Tone::Exact(0x8b5a2b)),
        "gray" | "grey" => known(Hue::Gray, 500),
        "lightgray" | "lightgrey" | "silver" => known(Hue::Gray, 300),
        "darkgray" | "darkgrey" => known(Hue::Gray, 400),
        _ => None,
    }
}

fn hex_color(hex: &str) -> Option<Ink> {
    let long: String = match hex.len() {
        3 | 4 => hex.chars().flat_map(|letter| [letter, letter]).collect(),
        6 | 8 => hex.to_owned(),
        _ => return None,
    };
    let number = |text: &str| u32::from_str_radix(text, 16).ok();
    let opacity = match long.get(6..8) {
        Some(last) => number(last)? as f32 / 255.,
        None => 1.,
    };
    let tone = match number(&long[..6])? {
        0xffffff => Tone::White,
        0x000000 => Tone::Black,
        color => Tone::Exact(color),
    };
    Some(Ink { tone, opacity })
}

/// Three numbers and maybe how opaque it is.
fn counted(name: &str, inside: &str) -> Option<Ink> {
    let parts = split(inside, |letter| letter == ',' || letter == '/' || letter.is_whitespace());
    let [a, b, c, rest @ ..] = &parts[..] else { return None };
    let opacity = match rest {
        [] => 1.,
        [opacity, ..] => share(opacity)?.clamp(0., 1.),
    };
    let [r, g, b] = if name.starts_with("rgb") {
        let part = |text: &str| match text.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().ok().map(|part| part / 100.),
            None => text.parse::<f32>().ok().map(|part| part / 255.),
        };
        [part(a)?, part(b)?, part(c)?]
    } else {
        let (hue, strength, light) = (angle(a)?, share(b)?, share(c)?);
        let reach = strength * light.min(1. - light);
        [0., 8., 4.].map(|offset: f32| {
            let k = (offset + hue / 30.).rem_euclid(12.);
            light - reach * (k - 3.).min(9. - k).clamp(-1., 1.)
        })
    };
    let whole = [r, g, b].map(|part| (part.clamp(0., 1.) * 255.).round() as u32);
    let ink = hex_color(&format!("{:06x}", whole[0] << 16 | whole[1] << 8 | whole[2]))?;
    Some(Ink { opacity, ..ink })
}

/// The colors of a gradient. Those without a place are spread evenly between the others.
pub fn stops(all: &[(Ink, Option<f32>)]) -> Vec<Stop> {
    let last = all.len().saturating_sub(1).max(1) as f32;
    let mut places: Vec<Option<f32>> = all.iter().map(|(_, at)| *at).collect();
    if let Some(first) = places.first_mut() {
        first.get_or_insert(0.);
    }
    if let Some(end) = places.last_mut() {
        end.get_or_insert(1.);
    }
    let mut told = Vec::new();
    for (index, (ink, _)) in all.iter().enumerate() {
        let at = places[index].unwrap_or_else(|| {
            let before = (0..index).rev().find_map(|i| places[i].map(|at| (i, at))).unwrap_or((0, 0.));
            let after = (index..places.len()).find_map(|i| places[i].map(|at| (i, at))).unwrap_or((last as usize, 1.));
            let way = (index - before.0) as f32 / (after.0 - before.0).max(1) as f32;
            before.1 + (after.1 - before.1) * way
        });
        told.push(Stop { ink: *ink, at: at.clamp(0., 1.) });
    }
    // A color that fades to nothing keeps its color, or it would go through grey.
    for index in 0..told.len() {
        if told[index].ink.opacity == 0. && told[index].ink.tone == Tone::Same {
            let beside = [index.wrapping_sub(1), index + 1];
            let next = beside.into_iter().filter_map(|i| told.get(i)).find(|stop| stop.ink.opacity > 0.);
            if let Some(tone) = next.map(|stop| stop.ink.tone) {
                told[index].ink.tone = tone;
            }
        }
    }
    told
}

/// A moment as programs know it: an exact one, or a day and a time at home.
pub fn moment(text: &str, zone: &TimeZone) -> Option<Timestamp> {
    let text = text.trim();
    if let Ok(moment) = text.parse::<Timestamp>() {
        return Some(moment);
    }
    if let Ok(millis) = text.parse::<i64>() {
        return Timestamp::from_millisecond(millis).ok();
    }
    let there = match text.parse::<civil::DateTime>() {
        Ok(moment) => moment,
        Err(_) => text.parse::<civil::Date>().ok()?.at(0, 0, 0, 0),
    };
    there.to_zoned_datetime(zone.clone()).ok().map(|there| there.timestamp())
}

/// The moments in every `during(from,until,first,last)`, as numbers. The error is a moment that nobody understands.
pub fn exact_times(text: &str, zone: &TimeZone) -> Result<String, String> {
    let (mut told, mut rest) = (String::new(), text);
    while let Some(start) = rest.find("during(") {
        let end = rest[start..].find(')').ok_or("during( has no end")?;
        let parts: Vec<_> = rest[start + 7..start + end].split(',').collect();
        let [from, until, first, last] = parts[..] else {
            return Err("during needs (from, until, first, last)".into());
        };
        let exact = |text: &str| moment(text, zone).ok_or(format!("during: “{}” is no moment", text.trim()));
        let (from, until) = (exact(from)?.as_millisecond(), exact(until)?.as_millisecond());
        told.push_str(&format!("{}during({from},{until},{first},{last})", &rest[..start]));
        rest = &rest[start + end + 1..];
    }
    told.push_str(rest);
    Ok(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_understood_however_they_are_written() {
        for (given, meant) in [
            ("slate-500", "gray-500"),
            ("emerald-100/50", "emerald-100/50"),
            ("[#ff8800]", "#ff8800"),
            ("#f80", "#ff8800"),
            ("rgb(255 136 0 / 50%)", "#ff8800/50"),
            ("rgba(255,136,0,0.5)", "#ff8800/50"),
            ("hsl(32, 100%, 50%)", "#ff8800"),
            ("var(--primary)", "accent"),
            ("muted-foreground", "quiet"),
            ("white/[0.08]", "white/8"),
            ("#fff", "white"),
            ("currentColor", "same"),
        ] {
            assert_eq!(color(given).map(|ink| ink.to_string()).as_deref(), Some(meant), "{given}");
        }
        assert!(color("url(#a)").is_none() && color("sparkle").is_none());
    }

    #[test]
    fn sizes_are_understood() {
        let is = |text: &str| scaled(text).map(|length| length.to_string());
        assert_eq!(is("4").as_deref(), Some("16"));
        assert_eq!(is("1/2").as_deref(), Some("50%"));
        assert_eq!(is("[1.5rem]").as_deref(), Some("24"));
        assert_eq!(length("during(0,10,0,100)%").unwrap().to_string(), "during(0,10,0,100)%");
        assert_eq!(is("huge"), None);
    }

    #[test]
    fn moments_are_those_at_home() {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        let home = moment("2026-12-25T14:00", &zone).unwrap();
        assert_eq!(home, moment("2026-12-25T12:00:00Z", &zone).unwrap());
        assert_eq!(home, moment("2026-12-25 12:00:00+00:00", &zone).unwrap());
        let exact = exact_times("width: during(1970-01-01T02:00,1970-01-01T03:00,0,100)%", &zone).unwrap();
        assert_eq!(exact, "width: during(0,3600000,0,100)%");
        assert!(exact_times("during(soon,later,0,1)", &zone).is_err());
    }

    #[test]
    fn a_gradient_never_fades_through_grey() {
        let all = stops(&[(color("blue-500").unwrap(), None), (color("transparent").unwrap(), None)]);
        assert_eq!((all[1].ink.to_string().as_str(), all[1].at), ("blue-500/0", 1.));
    }
}
