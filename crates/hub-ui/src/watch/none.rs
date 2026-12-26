//! A browser has tools of its own that say what a page is busy with.

use gpui_kit::App;

pub(crate) fn init(_: &mut App) {}

/// Whether anybody wants to know.
pub(crate) fn is_watched() -> bool {
    false
}

/// Writes nothing down, see `watch/mod.rs`.
pub fn mark(_: &str) {}
