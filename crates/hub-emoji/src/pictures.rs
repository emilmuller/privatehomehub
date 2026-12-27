use std::{collections::HashMap, sync::LazyLock};

use emojis::Emoji;

use crate::{plain, unpack};

/// The width of the drawing and what is in it.
static PICTURES: LazyLock<HashMap<&'static str, (&'static str, &'static str)>> = LazyLock::new(|| {
    let lines = unpack(include_bytes!("../data/pictures.txt.zst")).lines();
    let read = lines.filter_map(|line| {
        let (emoji, rest) = line.split_once('\t')?;
        Some((emoji, rest.split_once('\t')?))
    });
    read.collect()
});

fn picture(emoji: &Emoji) -> Option<&'static (&'static str, &'static str)> {
    let found = PICTURES.get(plain(emoji.as_str()).as_str());
    // Skin tones are not drawn, but the same without one is.
    found.or_else(|| PICTURES.get(plain(emoji.with_skin_tone(emojis::SkinTone::Default)?.as_str()).as_str()))
}

/// Whether it can be drawn here. The newest emoji cannot yet.
pub fn has_picture(emoji: &Emoji) -> bool {
    picture(emoji).is_some()
}

/// Draws an emoji as an SVG that is this many pixels wide and high.
pub fn svg(emoji: &Emoji, pixels: u32) -> Option<String> {
    let (width, body) = picture(emoji)?;
    let head = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{pixels}\" height=\"{pixels}\"");
    // The drawings leave some room around them, which small icons cannot afford.
    let view = if *width == "32" { "1 1 30 30".into() } else { format!("0 0 {width} {width}") };
    // The face in clouds fills its square to the corners, and would be a box between the round faces.
    if body.contains("M32 0H0v32h32z") {
        let round = "<clipPath id=\"round\"><circle cx=\"16\" cy=\"16\" r=\"14\"/></clipPath>";
        return Some(format!("{head} viewBox=\"{view}\">{round}<g clip-path=\"url(#round)\">{body}</g></svg>"));
    }
    Some(format!("{head} viewBox=\"{view}\">{body}</svg>"))
}

/// The same for a dark ground, on which nobody would see the few that are nearly black all over, such as notes and paws.
/// Those become as light as they were dark.
pub fn svg_on_dark(emoji: &Emoji, pixels: u32) -> Option<String> {
    let svg = svg(emoji, pixels)?;
    let (_, body) = picture(emoji)?;
    // A new moon is dark.
    let is_dark = emoji.as_str() != "🌑" && colors(body).all(|(_, color)| luminance(color) < 0.28);
    if !is_dark || colors(body).next().is_none() {
        return Some(svg);
    }
    let (mut light, mut from) = (String::with_capacity(svg.len()), 0);
    for (at, color) in colors(&svg) {
        light += &svg[from..at];
        for part in color {
            light += &format!("{:02x}", 255 - (255 - part) / 5);
        }
        from = at + 6;
    }
    Some(light + &svg[from..])
}

/// Every color in a drawing, and where its six digits begin.
fn colors(svg: &str) -> impl Iterator<Item = (usize, [u8; 3])> + '_ {
    svg.match_indices('#').filter_map(|(at, _)| {
        let digits = svg.get(at + 1..at + 7)?;
        let number = u32::from_str_radix(digits, 16).ok()?;
        Some((at + 1, [(number >> 16) as u8, (number >> 8) as u8, number as u8]))
    })
}

/// How light it looks, from 0 to 1.
fn luminance([red, green, blue]: [u8; 3]) -> f32 {
    (0.2126 * f32::from(red) + 0.7152 * f32::from(green) + 0.0722 * f32::from(blue)) / 255.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find;

    #[test]
    fn everything_can_be_seen_in_the_dark() {
        let changed = |emoji: &str| {
            let emoji = find(emoji).unwrap();
            svg(emoji, 16) != svg_on_dark(emoji, 16)
        };
        assert!(["🎶", "🐾", "♠️"].into_iter().all(changed));
        assert!(!["🌑", "🟤", "🏫", "👍"].into_iter().any(changed));
        let dark = |emoji: &&Emoji| {
            svg_on_dark(emoji, 16).is_some_and(|svg| {
                colors(&svg).next().is_some() && colors(&svg).all(|(_, color)| luminance(color) < 0.28)
            })
        };
        assert_eq!(emojis::iter().filter(dark).map(Emoji::as_str).collect::<Vec<_>>(), ["🌑"]);
    }

    #[test]
    fn nothing_is_a_box() {
        let is_cut = |emoji: &&Emoji| svg(emoji, 16).is_some_and(|svg| svg.contains("clip-path=\"url(#round)\""));
        assert_eq!(emojis::iter().filter(is_cut).map(Emoji::as_str).collect::<Vec<_>>(), ["😶‍🌫️"]);
    }

    #[test]
    fn nearly_everything_has_a_picture() {
        let missing: Vec<_> = emojis::iter().filter(|emoji| !has_picture(emoji)).map(Emoji::as_str).collect();
        assert!(missing.len() < 80, "{} have none: {missing:?}", missing.len());
        assert!(svg(find("👍🏽").unwrap(), 16).unwrap().contains("width=\"16\""));
    }
}
