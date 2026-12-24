use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How somebody wants to look in their calls.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub behind: Behind,
    /// More light on somebody who sits in the dark or in front of a window.
    pub light: bool,
    /// Skin without small spots and shine.
    pub soft: bool,
    /// The picture follows them when they move, and comes closer when they are far away.
    pub middle: bool,
}

/// What others see behind somebody.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behind {
    /// Their room, as it is.
    #[default]
    Room,
    /// Their room, a little out of focus.
    Soft,
    /// Their room, but nobody can tell what is in it.
    Blurred,
    Scene(Scene),
    /// A picture of their own.
    Picture(PathBuf),
}

/// Places that the graphics card paints, and that move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scene {
    Lamps,
    Aurora,
    Sea,
    Snow,
    Silk,
}

impl Scene {
    pub const ALL: [Self; 5] = [Self::Lamps, Self::Snow, Self::Aurora, Self::Sea, Self::Silk];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lamps => "Fairy lights",
            Self::Aurora => "Northern lights",
            Self::Sea => "Sunset",
            Self::Snow => "Snowy cabin",
            Self::Silk => "Gradient",
        }
    }

    /// One moment of it, small, as a JPEG.
    pub fn thumbnail(self) -> &'static [u8] {
        match self {
            Self::Lamps => include_bytes!("../thumbnails/lamps.jpg"),
            Self::Aurora => include_bytes!("../thumbnails/aurora.jpg"),
            Self::Sea => include_bytes!("../thumbnails/sea.jpg"),
            Self::Snow => include_bytes!("../thumbnails/snow.jpg"),
            Self::Silk => include_bytes!("../thumbnails/silk.jpg"),
        }
    }

    pub(crate) fn shader(self) -> &'static str {
        match self {
            Self::Lamps => include_str!("shaders/scenes/lamps.wgsl"),
            Self::Aurora => include_str!("shaders/scenes/aurora.wgsl"),
            Self::Sea => include_str!("shaders/scenes/sea.wgsl"),
            Self::Snow => include_str!("shaders/scenes/snow.wgsl"),
            Self::Silk => include_str!("shaders/scenes/silk.wgsl"),
        }
    }
}

impl Look {
    /// Whether there is nothing to do, and the picture of the camera can be sent as it is.
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Whether somebody counts on others not seeing their room.
    pub fn hides(&self) -> bool {
        self.behind != Behind::Room
    }
}
