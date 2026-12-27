//! A map to look at, with people and places on it.
//!
//! - [`MapView`] is the map itself. Put it anywhere, large or small, and give it [`Marker`]s.
//! - [`show_on_map`] opens the page with the large map, from anywhere in the app.
//! - [`Pieces`] fetches the map from the hub, and [`Names`] says in words where something is.
//!
//! The app draws the map itself, in its own colours and as sharp as the screen. Nothing outside the home hears of it.

mod camera;
mod cells;
mod marker;
mod names;
mod pieces;
mod view;
mod wish;

pub use camera::LABEL;
pub use hub_map::{Group, Palette, SURE, Sight, Spot, symbol};
pub use marker::{Looks, Marker, Symbol};
pub use names::Names;
pub use pieces::Pieces;
pub use view::{MapEvent, MapView};
pub use wish::{MAP, Wish, on_wish, show_on_map, take_wish};
