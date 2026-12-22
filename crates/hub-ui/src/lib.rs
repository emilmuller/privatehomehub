//! The look and feel of the desktop apps.
//!
//! Every platform has its own [`Style`]: Fluent on Windows, Aqua on macOS and Adwaita on Linux. Screens are written
//! once against the controls in this crate and look at home everywhere. To see another platform's style, start the
//! app with `HUB_STYLE` set to `windows`, `macos` or `gnome`, and `HUB_THEME` set to `light` or `dark`.

mod button;
mod field;
mod focus;
mod house;
mod icon;
mod page;
mod parts;
mod style;
mod window;

pub use button::{Button, Kind, Link};
pub use field::Field;
pub use house::{Frame, House, Place, Sky};
pub use icon::{Icon, logo};
pub use page::{PAGE_WIDTH, page, row};
pub use parts::{Avatar, Card, NavItem, Notice, Tone, details_row, progress_ring, progress_ring_on};
pub use style::{ActiveStyle, Colors, Metrics, Platform, Style, StyledText};
pub use window::{TitleBar, app_window_options};

use gpui_kit::{App, AssetSource};

/// Call once, right after the app has started.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    style::init(cx);
}

pub fn assets() -> impl AssetSource {
    gpui_kit::assets::AllAssets
}
