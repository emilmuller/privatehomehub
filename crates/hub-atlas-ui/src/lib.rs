//! The page with the map.
//!
//! [`page`] holds the map and everything on it, and [`list`] draws what is beside it: the search, the place that somebody
//! clicked on, or else people, saved places and what else the map can show. [`way`] is about directions, and [`layers`]
//! remembers what is turned on.
//!
//! Other parts of the app open it with [`hub_map_ui::show_on_map`].

mod layers;
mod list;
mod page;
mod way;

use hub_app::Section;
use hub_ui::Icon;

pub const MAP: Section =
    Section::new(hub_map_ui::MAP, "Map", Icon::Named("map"), |window, cx| page::MapPage::of(window, cx).into())
        .about("Places, directions and people")
        .size(1180., 780.)
        .finds(page::find_everywhere);
