//! The house: what is switched on, how warm it is and whether the door is locked, and everything that can be done about
//! it from here. Plugins bring the devices, and which one it was does not matter to anything in here but [`plugins`].
//!
//! - `state` knows all devices, and shows what somebody does at once, before the hub has answered.
//! - `signs` has the icons and colors of devices. What they say, and what is worth knowing about all of them, is in
//!   `hub_views::house`.
//! - `tile` shows a device among others, `controls` everything that it can do, and `dial` a temperature to turn.
//! - `page` is the section, `widget` what the widget shows of it, and `element` shows devices between other things, such as the
//!   words of the AI.
//! - `plugins` and `form` are where an administrator adds them, on the page with everything that is connected.

mod controls;
mod dial;
mod element;
mod form;
mod page;
mod plugins;
mod signs;
mod state;
mod tile;
mod widget;

pub use element::element;
use hub_app::{Section, Seen};
use hub_client::protocol::Audience;
use hub_ui::Icon;
pub use plugins::PluginList;
pub use state::follow_house;
pub use widget::{has_devices, widget};

pub const HOUSE: Section =
    Section::new("house", "Smart home", Icon::Named("smart-home"), |window, cx| page::HousePage::of(window, cx).into())
        .seen(Seen::By(
            Audience::Home,
            &[
                (Icon::Edit, "Everyone at home can use the devices."),
                (Icon::Shield, "Only administrators can add, change and remove plugins."),
            ],
        ))
        .about("Lights, heating, locks and sensors")
        .also("home assistant, lamps, temperature inside, door lock, smarthus, lys, varme")
        .finds(page::find_everywhere)
        .shows(page::shown);
