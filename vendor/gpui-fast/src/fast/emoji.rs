//! An emoji that says it is one is drawn in color, also if the font of the text has a black sign for the same character.
//!
//! Many fonts have a heart, a sun or an arrow of their own. In `❤️` a variation selector follows the heart, which says
//! that it is an emoji. Without this, whether it is drawn as one depends on the system and on the font around it.

use crate::{Font, FontId, FontRun, LineLayout, Pixels, PlatformTextSystem, font};
use smallvec::SmallVec;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

const IS_EMOJI: char = '\u{fe0f}';

/// The font of the system that has them.
static IN_COLOR: LazyLock<Font> = LazyLock::new(|| {
    font(if cfg!(target_os = "windows") {
        "Segoe UI Emoji"
    } else if cfg!(any(target_os = "macos", target_os = "ios")) {
        "Apple Color Emoji"
    } else {
        "Noto Color Emoji"
    })
});

pub(crate) fn layout_line(
    platform: &dyn PlatformTextSystem,
    text: &str,
    font_size: Pixels,
    runs: &[FontRun],
) -> LineLayout {
    if !text.is_ascii()
        && text.contains(IS_EMOJI)
        && let Ok(in_color) = platform.font_id(&IN_COLOR)
    {
        let mut layout = platform.layout_line(text, font_size, &split(text, runs, in_color));
        // The line keeps the height of its own fonts. Otherwise the text would move when somebody types a heart.
        let own = |run: &FontRun| {
            let own = FontRun { len: 1, font_id: run.font_id };
            let line = platform.layout_line(" ", font_size, &[own]);
            (line.ascent, line.descent)
        };
        if let Some((ascent, descent)) = runs.iter().map(own).reduce(|a, b| (a.0.max(b.0), a.1.max(b.1))) {
            (layout.ascent, layout.descent) = (ascent, descent);
        }
        return layout;
    }
    platform.layout_line(text, font_size, runs)
}

/// The same runs, with those emoji in runs of their own.
fn split(text: &str, runs: &[FontRun], in_color: FontId) -> SmallVec<[FontRun; 8]> {
    let mut all = SmallVec::new();
    let mut start = 0;
    for run in runs {
        let mut pieces = SmallVec::<[FontRun; 4]>::new();
        for part in text.get(start..start + run.len).unwrap_or_default().graphemes(true) {
            let font_id = if part.contains(IS_EMOJI) { in_color } else { run.font_id };
            match pieces.last_mut() {
                Some(last) if last.font_id == font_id => last.len += part.len(),
                _ => pieces.push(FontRun { len: part.len(), font_id }),
            }
        }
        if pieces.is_empty() {
            pieces.push(*run);
        }
        all.extend(pieces);
        start += run.len;
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_says_it_is_an_emoji_gets_the_other_font() {
        let [text, bold, emoji] = [FontId(0), FontId(1), FontId(2)];
        let of = |words: &str, runs: &[(usize, FontId)]| {
            let runs: Vec<_> = runs.iter().map(|&(len, font_id)| FontRun { len, font_id }).collect();
            split(words, &runs, emoji).iter().map(|run| (run.len, run.font_id)).collect::<Vec<_>>()
        };
        // A heart is three bytes, and so is what says that it is an emoji.
        assert_eq!(of("I ❤️ you", &[(12, text)]), [(2, text), (6, emoji), (4, text)]);
        assert_eq!(of("❤️❤️", &[(12, text)]), [(12, emoji)]);
        assert_eq!(of("I ❤ you", &[(9, text)]), [(9, text)]);
        // Other runs stay as they are, also beside one of the same font.
        assert_eq!(of("ab❤️c", &[(1, text), (1, text), (7, bold)]), [(1, text), (1, text), (6, emoji), (1, bold)]);
    }
}
