//! The sky over a place with its weather, moving: the sun, the moon and the stars where they stand, clouds that the light
//! goes through, and rain and snow that fall with the wind. Nothing in it is a photo or a drawing. The graphics card
//! works it out from the forecast.
//!
//! [`Weather`] is what the sky is like. The rest comes with the feature `draw`, for apps: [`Shot`] is what goes into one
//! picture, and [`Sky`] draws it.

#[cfg(feature = "draw")]
mod draw;
#[cfg(feature = "draw")]
mod scene;
mod weather;

#[cfg(feature = "draw")]
pub use draw::Sky;
#[cfg(feature = "draw")]
pub use hub_gpu::Picture;
#[cfg(feature = "draw")]
pub use scene::{Glass, Shot};
pub use weather::Weather;
