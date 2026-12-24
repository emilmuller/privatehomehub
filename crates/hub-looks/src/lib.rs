//! How somebody looks in a call: their room blurred or another place behind them, better light, and them in the middle.
//!
//! All of it happens on the graphics card of their own computer, before a picture is compressed and sealed. So nobody
//! else ever gets the picture of the room, not even the hub, and the hub has no work with it.

mod glance;
mod gpu;
mod look;
mod net;
mod people;
mod seen;
mod studio;
#[cfg(windows)]
mod windows;

pub use gpu::Gpu;
pub use look::{Behind, Look, Scene};
pub use studio::Studio;
pub use wgpu;
#[cfg(windows)]
pub use windows::Borrowed;
