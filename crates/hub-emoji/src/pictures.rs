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
    Some(format!("{head} viewBox=\"{view}\">{body}</svg>"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find;

    #[test]
    fn nearly_everything_has_a_picture() {
        let missing: Vec<_> = emojis::iter().filter(|emoji| !has_picture(emoji)).map(Emoji::as_str).collect();
        assert!(missing.len() < 80, "{} have none: {missing:?}", missing.len());
        assert!(svg(find("👍🏽").unwrap(), 16).unwrap().contains("width=\"16\""));
    }
}
