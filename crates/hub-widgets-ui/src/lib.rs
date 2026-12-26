//! Widgets on the desktop.
//!
//! [`widgets`] knows which ones somebody has on this computer and opens a window for each. [`places`] works out where they
//! can be, [`kinds`] is what they can show, and [`face`] draws that with what the other parts of the app bring.
//! [`gallery`] is the window to choose them.

mod face;
mod gallery;
mod kinds;
mod places;
mod widgets;

pub use gallery::WIDGETS;
use gpui_kit::App;
use hub_app::go_to;

/// Shows which widgets there are.
fn show_gallery(cx: &mut App) {
    go_to(WIDGETS.id, cx);
}

/// Shows everything that needs attention, also what is private.
fn all_that_needs_attention(cx: &mut App) {
    go_to(hub_day_ui::ATTENTION.id, cx);
}
