//! What the font of a text doesn't have is looked for in the emoji font first. Fonts with many signs, such as DejaVu Sans,
//! have some emoji too, but only in black, and cosmic-text asks those first.

use cosmic_text::{Fallback, FontSystem, PlatformFallback};
use std::sync::LazyLock;
use unicode_script::Script;

pub(crate) fn with_emoji_first(fonts: FontSystem) -> FontSystem {
    let (locale, fonts) = fonts.into_locale_and_db();
    FontSystem::new_with_locale_and_db_and_fallback(locale, fonts, EmojiFirst)
}

struct EmojiFirst;

impl Fallback for EmojiFirst {
    fn common_fallback(&self) -> &[&'static str] {
        static ALL: LazyLock<Vec<&'static str>> =
            LazyLock::new(|| ["Noto Color Emoji"].iter().chain(PlatformFallback.common_fallback()).copied().collect());
        &ALL
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        PlatformFallback.script_fallback(script, locale)
    }
}
