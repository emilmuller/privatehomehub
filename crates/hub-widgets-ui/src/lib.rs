//! Widgets, on the desktop and on Home.
//!
//! [`kinds`] is what they can show, and [`face`] draws that with what the other parts of the app bring. Both are the same
//! wherever a widget is, so a new one is added there and nowhere else.
//!
//! On a desktop with room for them, somebody puts them where they want: [`widgets`] knows which ones they have on this
//! computer and opens a window for each, see [`widget`], and [`places`] works out where those can be. On Home the hub
//! chooses, and so it does for what [`for_you`] shows. [`gallery`] is the window where people choose themselves, for both.
//! [`samples`] shows somebody what there is, and [`wanted`](mod@wanted) is what they always or never want.

mod face;
mod for_you;
mod gallery;
mod kinds;
mod places;
mod samples;
mod wanted;
mod widget;
mod widgets;

pub use face::Face;
pub use gallery::{SHOW_WIDGETS, WIDGETS};
use gpui_kit::App;
use hub_app::go_to;
pub use kinds::{Extent, HIGH_ON_HOME, Kind};
pub use samples::{Offer, has_offers, offer_no_more};
pub use wanted::wanted;
pub use widgets::{Widgets, lock};

/// Shows which widgets there are.
pub fn show_gallery(cx: &mut App) {
    go_to(WIDGETS.id, cx);
}

/// Shows everything that needs attention, also what is private.
fn all_that_needs_attention(cx: &mut App) {
    go_to(hub_day_ui::ATTENTION.id, cx);
}
