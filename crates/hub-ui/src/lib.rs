//! The look and feel of the desktop apps.
//!
//! The window looks out on the home: the house, under the sky that is outside right now. What belongs together lies on
//! [`glass`] in front of it, and whatever you touch or select lights up like a lamp. It is the same on every platform.
//! Only what people do without looking stays as they know it from their system, such as the window buttons.
//!
//! - Colours, sizes and fonts come from `cx.style()`. Text gets them with [`StyledText`].
//! - Things that belong together go in a [`Card`], and a [`Tile`] is a card that leads somewhere.
//! - What appears uses [`motion::Rise`]. Controls bring their own movement.
//!
//! To see the app in another light, start it with `HUB_THEME` set to `light` or `dark`. `HUB_STYLE` set to `windows`,
//! `macos` or `gnome` shows the window buttons of another system.

mod button;
mod choose;
mod dialog;
mod field;
mod focus;
mod glass;
mod house;
mod icon;
mod light;
pub mod motion;
mod page;
mod parts;
mod passing;
mod people;
mod region;
mod style;
mod tick;
mod window;

pub use button::{Button, Kind, Link};
pub use choose::{Choice, DateField, Picked, Segmented, date_state, flyout, menu, menu_at, switch};
pub use dialog::{Sure, close_dialog, dialog_buttons, dialog_content, open_dialog};
pub use field::Field;
pub use glass::{FLOATING_SHADOW, floating_glass, glass};
pub use house::{Backdrop, Place, Sky, Weather};
pub use icon::{Assets, Icon, logo};
pub use light::{Light, glow, shine};
pub use page::{PAGE_WIDTH, page, row};
pub use parts::{
    Card, Door, NavItem, Navigation, Notice, Tile, Tone, badge, details_row, nav_is_narrow, nav_width, progress_ring,
    progress_ring_on,
};
pub use passing::passing;
pub use people::{Avatar, Portrait, Profile, colors_of};
pub use region::{Region, region};
pub use style::{
    ActiveStyle, Appearance, Colors, Metrics, Platform, Style, StyledText, home_place, outlook, set_place, set_weather,
};
pub use tick::Tick;
pub use window::{TitleBar, app_window_options, remove_system_shadow};

use gpui_kit::App;

/// Call once, right after the app has started with [`Assets`].
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    style::init(cx);
}
