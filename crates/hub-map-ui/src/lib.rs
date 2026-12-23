//! A map to look at, with people and places on it.
//!
//! - [`MapView`] is the map itself. Put it anywhere, large or small, and give it [`Marker`]s.
//! - [`Pieces`] fetches the map from the hub, and says in words where something is.
//!
//! The app draws the map itself, in its own colours and as sharp as the screen. Nothing outside the home hears of it.

mod camera;
mod cells;
mod marker;
mod pieces;
mod view;

pub use camera::LABEL;
pub use hub_map::{SURE, Spot};
pub use marker::{Looks, Marker};
pub use pieces::Pieces;
pub use view::{MapEvent, MapView};
