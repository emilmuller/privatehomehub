//! Texts that are nothing but emoji, which are shown large.

use unicode_segmentation::UnicodeSegmentation;

/// The emoji it is, if there are one to three and nothing else.
pub fn only_emoji(text: &str) -> Option<Vec<&str>> {
    let parts = text.graphemes(true).filter(|part| !part.trim().is_empty());
    let all: Vec<&str> = parts.take(4).collect();
    ((1..=3).contains(&all.len()) && all.iter().all(|part| emojis::get(part).is_some())).then_some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_emoji_are_shown_large() {
        assert_eq!(only_emoji("❤️"), Some(vec!["❤️"]));
        assert_eq!(only_emoji(" 👨‍👩‍👧 🎉"), Some(vec!["👨‍👩‍👧", "🎉"]));
        assert_eq!(["🎉🎉🎉🎉", "ok 👍", "", "5"].map(only_emoji), [None, None, None, None]);
    }
}
