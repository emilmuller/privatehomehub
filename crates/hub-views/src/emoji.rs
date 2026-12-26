//! Texts that are nothing but emoji, which are shown large.

use unicode_segmentation::UnicodeSegmentation;

/// How many emoji it is, if there are one to three and nothing else.
pub fn only_emoji(text: &str) -> Option<usize> {
    let mut parts = text.graphemes(true).filter(|part| !part.trim().is_empty());
    let all: Vec<&str> = parts.by_ref().take(4).collect();
    ((1..=3).contains(&all.len()) && all.iter().all(|part| emojis::get(part).is_some())).then_some(all.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_emoji_are_shown_large() {
        assert_eq!(["❤️", " 👨‍👩‍👧 🎉", "🍲"].map(only_emoji), [Some(1), Some(2), Some(1)]);
        assert_eq!(["🎉🎉🎉🎉", "ok 👍", "", "5"].map(only_emoji), [None; 4]);
    }
}
