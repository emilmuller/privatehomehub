//! Every page there is, and the ways to them: Home, the bar with all pages, the settings, and where a click leads.
//!
//! These are the same on a computer, a phone and in a browser. What differs is a [`Device`], which the program says when
//! it starts. The windows themselves are up to the program, and so is how somebody gets in.
//!
//! - [`sections`](mod@sections) lists everything. A new feature adds its section there.
//! - [`leads`] opens whatever something leads to.
//! - [`home`] is the page to start from, [`behind`] what is behind it, and [`dock`] its pages in the order of this home.
//! - [`Settings`] has a page for each thing to set, see [`pages`].
//! - [`look`] is how the app looks on this device.

mod account;
pub mod behind;
mod confirm;
mod device;
pub mod dock;
pub mod home;
mod hub_details;
pub mod leads;
pub mod look;
pub mod pages;
mod recovery_code;
pub mod sections;
mod settings;

use gpui_kit::App;

pub use account::account_menu;
pub use confirm::confirm_first;
pub use device::{Device, HubHere, Leaves, Offers, Run, Update, UpdateIsHere, is as is_on};
pub use hub_details::hub_details;
pub use recovery_code::{KEEP, print_button};
pub use settings::{Settings, open_profile};

/// Everything here works after this. The program has said where it runs before, see [`is_on`].
pub fn init(cx: &mut App) {
    cx.set_global(UpdateIsHere::default());
    leads::init(cx);
    hub_find_ui::init(cx);
    // What the AI designs has parts of other crates in it, on every device.
    hub_elements_ui::asks(hub_chat_ui::ask, hub_chat_ui::press, cx);
    hub_elements_ui::draws(hub_calendar_ui::element, cx);
    hub_elements_ui::draws(hub_files_ui::element, cx);
    hub_elements_ui::draws(hub_house_ui::element, cx);
    hub_house_ui::follow_players(cx);
    hub_elements_ui::draws(hub_attachments_ui::element, cx);
    hub_elements_ui::attaches(hub_attachments_ui::in_form, cx);
    hub_elements_ui::shows_photos(hub_files_ui::designed_photo, cx);
}
