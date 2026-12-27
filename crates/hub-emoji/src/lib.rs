//! Icons that people choose for their things, such as a calendar or a list. Each is an emoji, because every device, every
//! other program and the AI knows what it is. How it looks comes from here, so that it is the same everywhere and sharp
//! at small sizes: Fluent Emoji by Microsoft, and round flags.

pub use emojis::{Emoji, Group};

#[cfg(feature = "pictures")]
mod pictures;
#[cfg(feature = "pictures")]
mod words;

#[cfg(feature = "pictures")]
pub use pictures::{has_picture, svg, svg_on_dark};
#[cfg(feature = "pictures")]
pub use words::{Languages, best, search, suggest};

/// Every one, without the variants for skin tones.
pub fn all() -> impl Iterator<Item = &'static Emoji> {
    emojis::iter()
}

/// The one way to write an emoji, if this is one and nothing else.
pub fn find(text: &str) -> Option<&'static Emoji> {
    emojis::get(text.trim())
}

/// Without the mark that asks for a picture in color, which some write and others do not.
#[cfg(feature = "pictures")]
fn plain(emoji: &str) -> String {
    emoji.replace('\u{fe0f}', "")
}

#[cfg(feature = "pictures")]
fn unpack(packed: &[u8]) -> &'static str {
    let text = zstd::decode_all(packed).expect("was packed with the same");
    String::from_utf8(text).expect("was written as text").leak()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_an_emoji_is() {
        let written = |text| find(text).map(Emoji::as_str);
        assert_eq!(written("⚽"), Some("⚽"));
        assert_eq!(written(" ❤ "), Some("❤️"));
        assert_eq!(written("🇳🇴"), Some("🇳🇴"));
        assert_eq!(written("football"), None);
        assert_eq!(written("⚽⚽"), None);
        assert_eq!(written(""), None);
    }
}
