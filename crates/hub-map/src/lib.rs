//! A map of the world, made from OpenStreetMap.
//!
//! It is made of tiles, as all such maps are. Whoever asks for a single tile says rather exactly where they look, or
//! where somebody they follow is. So nobody asks for tiles here: the hub fetches whole [`Piece`]s, and the apps get
//! whole pieces from the hub and find the tiles in there by themselves. The most detailed piece is about 10 km wide in
//! Oslo and 20 km at the equator, and that is as much as the hub, or whoever it gets the map from, can learn.
//!
//! - [`Spot`] and [`Tile`] are about where things are.
//! - [`Pack`] is a piece on its way from the hub to an app.
//! - `read` finds out what is in a tile, and `draw` makes a picture of it, in our own colours and as sharp as the
//!   screen is. `route` finds the way from one place to another. `labels` puts the names, the numbers of the houses and the [`Sight`]s on top.

mod pack;
mod place;
mod town;

#[cfg(feature = "draw")]
mod draw;
#[cfg(feature = "draw")]
mod labels;
#[cfg(feature = "read")]
mod landmarks;
#[cfg(feature = "read")]
mod lines;
#[cfg(feature = "draw")]
mod names;
#[cfg(feature = "read")]
mod nearby;
#[cfg(feature = "read")]
mod read;
#[cfg(feature = "read")]
mod route;
#[cfg(feature = "draw")]
mod sights;

pub use pack::{BadPack, Pack, PackBuilder};
pub use place::{Piece, Spot, Tile, World};
pub use town::{Business, Exact, House, Street, Town};

#[cfg(feature = "draw")]
pub use {
    draw::{Palette, Picture, draw},
    labels::{Frame, Labels, Lettering, labels},
    sights::{Group, Sight, symbol},
};
#[cfg(feature = "read")]
pub use {
    landmarks::{DISTRICTS, Landmark, landmarks},
    nearby::{SURE, describe},
    read::{Map, Shapes},
    route::{Route, Step, Turn, Way, needed, route},
};
