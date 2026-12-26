//! Pictures that move.
//!
//! A [`Camera`] or a [`Screen`] gives pictures that stay on the graphics card. A [`Compressor`] makes them small, an
//! [`Opener`] makes them big again, and [`Gpu::show`] turns them into something an app can draw. Everything is written
//! for conversations: one picture in, one picture out, and none waits for the next.
//!
//! So far only Windows has this. Elsewhere, nothing can be opened.

mod coding;
#[cfg(any(windows, test))]
mod pacing;
pub mod pretend;
#[cfg(windows)]
mod windows;

use std::time::Duration;

pub use coding::{Chain, Coding};
#[cfg(windows)]
pub use windows::{
    Camera, Compressor, FilmOpener, Gpu, Handles, Lent, Opener, Plain, Screen, Texture, Turn, cameras, glimpse, offers,
};

#[derive(Debug, thiserror::Error)]
pub enum VideoError {
    #[error("there is none")]
    None,
    /// It was there a moment ago and will not come back, such as a window that was closed.
    #[error("it is gone")]
    Gone,
    #[error("the system does not allow it")]
    NotAllowed,
    /// Some editions of Windows for Europe and Korea come without the parts for films and cameras.
    #[error("this Windows needs its Media Feature Pack for video")]
    NoMedia,
    /// The graphics card did not answer in time.
    #[error("it took too long")]
    TooSlow,
    #[error("{0}")]
    System(String),
}

pub type Result<T> = std::result::Result<T, VideoError>;

/// How big pictures are and how many there are in a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub pace: u32,
}

impl Shape {
    /// The same shape, but not higher than this. Compressing needs even numbers.
    pub fn within(self, height: u32) -> Self {
        let height = self.height.min(height).max(2);
        let width = (u64::from(self.width) * u64::from(height) / u64::from(self.height.max(1))) as u32;
        Self { width: width.max(2) & !1, height: height & !1, ..self }
    }

    /// The same shape, but large enough for every graphics card to compress it. Without this, a window that is very
    /// narrow or very low could not be shared.
    pub fn large_enough(self) -> Self {
        let times = 192_u32.div_ceil(self.width.max(1)).max(128_u32.div_ceil(self.height.max(1)));
        Self { width: self.width * times, height: self.height * times, ..self }
    }

    /// The bits a second at which more would not look better.
    pub fn enough(self, coding: Coding) -> u32 {
        let pixels = u64::from(self.width * self.height) * u64::from(self.pace);
        // In hundredths of a bit for each pixel.
        let each = match coding {
            Coding::Av1 => 10,
            Coding::Hevc => 12,
            _ => 18,
        };
        (pixels * each / 100) as u32
    }

    /// The size that looks best with so many bits a second. A small sharp picture beats a big one full of blocks.
    pub fn fitting(self, coding: Coding, bits: u32) -> Self {
        let heights = [2160, 1440, 1080, 720, 540, 360, 270, 180];
        let shapes =
            heights.into_iter().filter(|height| *height <= self.height.max(180)).map(|height| self.within(height));
        let mut shapes = shapes.chain([self.within(180)]);
        // Pictures still look good with a quarter of what would be enough.
        shapes.find(|shape| shape.enough(coding) / 4 <= bits).unwrap_or_else(|| self.within(180))
    }
}

/// A picture for the app to draw: blue, green, red and opacity, one byte each, row after row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Image {
    /// As in a mirror, which is how people know themselves.
    pub fn mirrored(mut self) -> Self {
        for row in self.data.chunks_exact_mut(self.width as usize * 4) {
            row.as_chunks_mut::<4>().0.reverse();
        }
        self
    }
}

/// A compressed picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compressed {
    /// Since the beginning.
    pub at: Duration,
    /// How many pictures back the one is that it builds on, or zero if it needs no other.
    pub back: u8,
    pub data: Vec<u8>,
}

/// A camera to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

/// A screen or the window of an app, to share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub is_window: bool,
    /// The process that a window belongs to, if what that plays is the sound of this app and of nothing else.
    pub program: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_get_smaller_when_there_is_less_room() {
        let camera = Shape { width: 1920, height: 1080, pace: 30 };
        let height = |bits| camera.fitting(Coding::H264, bits).height;
        assert_eq!([20_000_000, 3_000_000, 1_500_000, 400_000, 50_000].map(height), [1080, 1080, 720, 360, 180]);
        assert_eq!(camera.within(720), Shape { width: 1280, height: 720, pace: 30 });
        assert_eq!(camera.within(4000), camera);
    }

    #[test]
    fn narrow_and_low_windows_are_large_enough() {
        let enough = |width, height| {
            let Shape { width, height, .. } = Shape { width, height, pace: 30 }.large_enough();
            (width, height)
        };
        assert_eq!(enough(320, 180), (320, 180));
        assert_eq!(enough(28, 180), (196, 1260));
        assert_eq!(enough(1200, 40), (4800, 160));
    }
}
