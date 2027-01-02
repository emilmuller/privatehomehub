//! The house: what is switched on, how warm it is and whether the door is locked, and everything that can be done about
//! it from here. Plugins bring the devices, and which one it was does not matter to anything in here but [`plugins`].
//!
//! - `state` knows all devices, and shows what somebody does at once, before the hub has answered.
//! - `signs` has the icons and colors of devices. What they say, and what is worth knowing about all of them, is in
//!   `hub_views::house`.
//! - `tile` shows a device among others, `controls` everything that it can do, and `dial` a temperature to turn.
//! - `upcoming` shows what is going to happen with a device, and has the window where somebody schedules a change.
//! - `details` has everything about one device of the hub's own smart home, and `history` draws what a value was over time.
//! - `network` shows the Thread network: who passes messages on for whom, and whether it is healthy.
//! - `electricity` shows what electricity costs and which device used how much, and `contract` is the window where somebody
//!   enters what the home pays.
//! - `automations` has what the house does by itself, and why. `preview` draws what a change of one would do.
//! - `page` is the section, `widget` what the widget shows of it, `alone` the widget of a single device, and `element` shows devices between other things, such as the
//!   words of the AI.
//! - `arrange` is the window with all floors and rooms, and what can be done with each of them.
//! - `appliance` is the window for a lamp or an appliance that a plug or bulbs control, and shows what does.
//! - `add` is the window for a new device, `scan` reads its code with the camera, and both only exist for the hub's own
//!   smart home.
//! - `import` is the window for moving here from Home Assistant, and the list of the automations that wait since then.
//! - `plugins` and `form` are where an administrator adds them, on the page with everything that is connected.

mod add;
mod air;
mod alone;
mod appliance;
mod arrange;
mod automations;
mod contract;
mod controls;
mod cover;
mod details;
mod dial;
mod electricity;
mod element;
mod form;
mod from_hub;
mod heating;
mod history;
mod import;
mod nearby;
mod network;
mod other_apps;
mod page;
mod parts;
mod phone_remote;
mod plugins;
mod preview;
mod price_tile;
#[cfg_attr(target_family = "wasm", allow(dead_code))]
mod remote;
mod scan;
mod scene;
mod signs;
mod state;
mod tile;
mod upcoming;
mod update;
mod weekly;
mod widget;

pub use alone::DeviceWidget;
pub use element::element;
pub use from_hub::follow_players;
use hub_app::{Section, Seen};
use hub_client::protocol::Audience;
use hub_ui::Icon;
pub use plugins::PluginList;
pub use price_tile::{follow_price, has_price, price_widget};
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
        .also("home assistant, lamps, temperature inside, door lock, smarthus, lys, varme, electricity price, power use, strøm, strømpris")
        .finds(page::find_everywhere)
        .opens(page::opens)
        .shows(page::shown);
