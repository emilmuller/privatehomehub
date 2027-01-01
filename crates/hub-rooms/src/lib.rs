//! Clean 3D models of homes.
//!
//! A [`Home`] says in numbers what stays in a home when everybody moves out: floors with their rooms, doors and windows,
//! stairs, the roof, and what is built in. It is the same for every way in which a home gets into the hub, and people can
//! change it. [`Model::new`] makes triangles of it, and [`Model::shine`] works out how the daylight and every lamp fall on
//! them. That takes a few seconds and is only needed once, so that drawing is quick on any computer, and lamps can still be
//! switched, dimmed and coloured one by one.

mod area;
mod build;
mod fixtures;
mod home;
mod light;
mod model;
mod rays;
mod spaces;
mod things;

pub use home::{
    Bars, Floor, Ground, Home, Lamp, LampKind, Material, Opening, OpeningKind, Outline, Paint, Pattern, Roof, Room,
    Shape, Side, Thing,
};
pub use light::{Care, Picture};
pub use model::{Corner, Face, FaceKind, LAMPS, Light, Model, Piece, PieceKind};
pub use spaces::Space;
