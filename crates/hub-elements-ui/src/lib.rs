//! Draws what the AI makes for people to look at and use: whole screens, and the pieces in its answers.
//!
//! The hub says what is to be seen, as [`Part`]s, and this crate gives it the look of the rest of the app. So nothing
//! the AI makes can look out of place.
//!
//! - [`Live`] is one program that runs on the hub: what it shows, what it remembers, and what happens when somebody
//!   presses something.
//! - `draw`, `items`, `chart`, `form` and `drawing` draw the parts, and `design` what the AI has designed itself. `doers` is
//!   about who does something, in a form.
//! - `on_device` has programs run here, in a page that reaches nothing.
//! - [`with_figures`] lets any text show diagrams and formulas, which `larger` opens in a window of their own.
//! - [`links`] keeps links from running programs.
//! - [`written`] draws what people write to each other, and [`look`] says how text to read looks everywhere.
//! - [`Screens`] knows all programs of a home, [`additions`] shows what they add to a page of ours, [`ProgramWidget`] what
//!   they bring for the desktop, and [`Gallery`] all elements that the AI has saved.
//! - Events, photos and other things of the home are drawn by the crates they belong to, see [`draws`].

mod additions;
mod change;
mod chart;
mod design;
mod doers;
mod draw;
mod drawing;
mod figures;
mod form;
mod gallery;
mod hug;
mod items;
mod larger;
pub mod links;
mod live;
pub mod look;
mod on_device;
mod own;
mod paint;
mod screens;
mod widget;
pub mod written;

pub use additions::{Additions, additions};
pub use change::{Half, ask_for_change, ask_to_change, ask_to_remove};
pub use figures::{ready, with_figures};
pub use gallery::Gallery;
pub use live::{Live, OnWidget, Program, Room};
pub use own::{Attached, Pressed, ask, asks, attaches, draws, press, shows_photos};
pub use screens::{Brought, SCREEN, Screens, go_to_screen_at};
pub use widget::ProgramWidget;

use hub_client::protocol::screens::{Act, Button as ButtonPart};
use hub_ui::Icon;

/// The icon of a button.
fn icon_of(button: &ButtonPart) -> Option<Icon> {
    let name = button.icon.as_deref()?;
    // The phone is a device among the icons, and this button calls somebody.
    let calls = matches!(&button.press, Act::Link(address) if address.starts_with("tel:"));
    Some(icon(if calls && name == "phone" { "call" } else { name }))
}

/// The icon with this name, or one that goes with anything.
pub fn icon(name: &str) -> Icon {
    Icon::named(name).unwrap_or(Icon::Named("layout-grid"))
}
