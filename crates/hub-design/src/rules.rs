//! What everything that draws a design does the same way.

use std::ops::Range;

use hub_protocol::design::{Fill, Node, Stop, Tone};

use crate::{Rgba, Scheme, Surface, Use};

/// How large words are that do not say so, like `text_body` in the app. See `docs/reading.md`.
pub const BODY: f32 = 15.;
/// Nothing is smaller than this, except in a drawing, which grows as a whole.
pub const SMALLEST: f32 = 12.;

/// Words that are so large that they need less contrast to be read.
pub fn is_large(size: f32, weight: u16) -> bool {
    size >= 24. || size >= 18. && weight >= 600
}

/// Whether there is something in it that can be narrower than it would like to be, when it has too little room in a row.
pub fn gives_way(node: &Node) -> bool {
    let is_whole = node.text.whole == Some(true) && node.text.lines.is_none();
    if !node.words.is_empty() {
        return !is_whole;
    }
    let is_fixed = node.icon.is_some() || node.photo.is_some() || node.drawing.is_some();
    !is_whole && !is_fixed && (node.inside.is_empty() || node.inside.iter().any(gives_way))
}

impl Scheme {
    /// The colors of a fill, as they look on what is behind it.
    pub fn stops(&self, fill: &Fill, behind: &Surface) -> Vec<(Rgba, f32)> {
        let stops: &[Stop] = match fill {
            Fill::Plain(ink) => return vec![(self.paint(*ink, Use::Back, behind), 0.)],
            Fill::Line { stops, .. } | Fill::Round { stops, .. } | Fill::Around { stops, .. } => stops,
        };
        let has_color = |stop: &&Stop| stop.ink.opacity > 0. && stop.ink.tone != Tone::Same;
        let each = stops.iter().enumerate().map(|(index, stop)| {
            if has_color(&stop) {
                return (self.paint(stop.ink, Use::Back, behind), stop.at);
            }
            // From a color to nothing is from a color to the same one without any of it. Otherwise it gets gray.
            let near = stops[..index].iter().rev().find(has_color).or(stops[index..].iter().find(has_color));
            let color = near.map_or(behind.color, |stop| self.paint(stop.ink, Use::Back, behind));
            (color.faded(0.), stop.at)
        });
        each.collect()
    }
}

/// Those that are pictures although they are among the signs, where most fonts have black ones for some of them.
const PICTURES: &str = "⌚⌛⏩⏪⏫⏬⏰⏳◽◾☔☕♈♉♊♋♌♍♎♏♐♑♒♓♿⚓⚡⚪⚫⚽⚾⛄⛅⛎⛔⛪⛲⛳⛵⛺⛽✅✊✋✨❌❎❓❔❕❗➕➖➗➰➿⬛⬜⭐⭕";

/// The parts of a text that are emoji, and those that are not.
pub fn pieces(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut pieces: Vec<(Range<usize>, bool)> = Vec::new();
    let mut letters = text.char_indices().peekable();
    while let Some((start, letter)) = letters.next() {
        let next = letters.peek().map(|(_, next)| *next);
        let joins = matches!(letter, '\u{fe0f}' | '\u{200d}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}');
        let was_emoji = pieces.last().is_some_and(|(_, is_emoji)| *is_emoji);
        let is_emoji = matches!(letter, '\u{1f000}'..='\u{1fbff}')
            || PICTURES.contains(letter)
            || next == Some('\u{fe0f}')
            || joins && was_emoji;
        let end = start + letter.len_utf8();
        match pieces.last_mut() {
            Some((range, same)) if *same == is_emoji => range.end = end,
            _ => pieces.push((start..end, is_emoji)),
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_are_found_among_words() {
        let told = |text: &'static str| {
            pieces(text).into_iter().map(|(range, is_emoji)| (&text[range], is_emoji)).collect::<Vec<_>>()
        };
        assert_eq!(told("Hi 🎉❤️ you"), [("Hi ", false), ("🎉❤️", true), (" you", false)]);
        assert_eq!(told("★ 4.5 → ✓"), [("★ 4.5 → ✓", false)]);
        assert_eq!(told("👨‍👩‍👧"), [("👨‍👩‍👧", true)]);
        assert!(told("").is_empty());
    }
}
