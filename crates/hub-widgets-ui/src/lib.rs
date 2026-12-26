//! Widgets on the desktop.
//!
//! [`widgets`] knows which ones somebody has on this computer and opens a window for each, see [`widget`]. [`places`] works out where they
//! can be, [`kinds`] is what they can show, and [`face`] draws that with what the other parts of the app bring.
//! What [`for_you`] shows is chosen by the hub.
//! [`gallery`] is the window to choose them, and [`samples`] shows somebody what there is.

mod face;
pub mod for_you;
mod gallery;
mod kinds;
mod places;
mod samples;
mod widget;
mod widgets;

pub use gallery::{SHOW_WIDGETS, WIDGETS};
use gpui_kit::App;
use hub_app::go_to;
pub use samples::{Offer, has_offers, offer_no_more};
pub use widgets::{Widgets, lock};

/// Shows which widgets there are.
pub fn show_gallery(cx: &mut App) {
    go_to(WIDGETS.id, cx);
}

/// Shows everything that needs attention, also what is private.
fn all_that_needs_attention(cx: &mut App) {
    go_to(hub_day_ui::ATTENTION.id, cx);
}
