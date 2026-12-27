//! The page with the map.
//!
//! [`page`] holds the map and everything on it, and [`list`] draws what is beside it: the search, people and saved
//! places. [`card`] tells more about what is selected, at its marker on the map. [`options`] opens what else the map can
//! show, [`settings`] remembers what of that is turned on, and [`hub_views::map`] hands a place to the map app that people use for the way there: those
//! know the traffic and the buses, which the hub never will.
//!
//! Other parts of the app open it with [`hub_map_ui::show_on_map`].

mod card;
mod list;
mod options;
mod page;
mod settings;

use hub_app::{Section, Seen};
use hub_ui::Icon;
pub use settings::MAP_SETTINGS;

pub const MAP: Section = Section::new(hub_map_ui::MAP, "Map", Icon::Named("map"), |window, cx| {
    page::MapPage::of(window, cx).into()
})
.seen(Seen::Each)
.about("Places, people, events and photos")
.also("where is everyone, find my phone, directions, route, traffic, navigation, share my location, google maps, kart")
.size(1180., 780.)
.finds(page::find_everywhere);
