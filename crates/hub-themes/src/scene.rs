use crate::Color;

/// What stands behind the sign-in, and behind Home as long as there is no photo.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Scene {
    /// Nothing. The app is as plain as the others on this computer.
    #[default]
    None,
    /// The earth from space, as it is right now.
    Earth,
    /// The moon, where the sun is low and every crater throws a shadow.
    Moon,
    /// Mars, as the sun shines on it right now.
    Mars,
    /// A land made of numbers.
    Land(Box<Land>),
}

impl Scene {
    /// Whether something falls, flies or bursts in it, so that a slow picture would show.
    pub fn is_lively(&self) -> bool {
        matches!(self, Self::Land(land) if land.falls.is_some() || land.fireworks > 0. || land.lanterns)
    }
}

/// A piece of land under a sky: ridges behind each other in the mist, with what grows, stands, falls and glows there.
///
/// Amounts go from 0 to 1. Places in the picture go from -1 at the bottom to 1 at the top, and
/// sidewards from -1 to 1. Keep the left half calm and rather dark, because words lie there.
#[derive(Debug, Clone, PartialEq)]
pub struct Land {
    /// The sky from above, in the middle, and at the horizon.
    pub sky: [Color; 3],
    pub stars: f32,
    pub northern_lights: f32,
    pub clouds: f32,
    pub light: Light,
    /// How high the horizon is in the picture.
    pub horizon: f32,
    /// How many ridges there are, from 2 to 9.
    pub ridges: u8,
    /// From 0 for gentle hills to 1 for steep mountains.
    pub steep: f32,
    /// The colors of the ridges furthest away and closest.
    pub far: Color,
    pub near: Color,
    /// What is right in front: grass, sand or snow.
    pub ground: Color,
    pub trees: Option<Trees>,
    pub mist: f32,
    /// How much snow lies on mountains, trees and roofs.
    pub snow: f32,
    /// How high the water stands in the picture, if there is any. It lies in front and shows everything upside down.
    pub water: Option<f32>,
    pub falls: Option<Falls>,
    /// The color of windows, candles and lanterns.
    pub lamps: Color,
    /// Two colors for northern lights and fireworks.
    pub bright: [Color; 2],
    pub stands: Option<Stands>,
    pub fireworks: f32,
    /// Lamps of clay on the water.
    pub floating_lamps: bool,
    /// Lanterns of paper that rise into the sky.
    pub lanterns: bool,
    /// Another number, another skyline and other clouds.
    pub shape: u8,
}

/// The sun or the moon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub x: f32,
    pub y: f32,
    /// 0 if only its light is to be seen.
    pub size: f32,
    /// How far its light reaches.
    pub glow: f32,
    pub color: Color,
    /// How much of a moon is lit. 1 for a sun.
    pub lit: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trees {
    pub kind: Tree,
    /// Every tree has something between these two.
    pub colors: [Color; 2],
    /// How large they are. 1 is usual.
    pub size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tree {
    Fir,
    Round,
}

/// What falls from the sky or flies around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Falls {
    pub kind: Falling,
    pub colors: [Color; 2],
    pub amount: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Falling {
    Snow,
    Petals,
    Leaves,
    Fireflies,
}

/// What people have built there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    /// A palace with domes, like those on the lakes of Rajasthan.
    Palace,
    /// A large fir with lamps and a star.
    DecoratedTree,
}

impl Default for Land {
    fn default() -> Self {
        Self {
            sky: [Color(0x0d1b33), Color(0x2f4a72), Color(0x8fa6bf)],
            stars: 0.,
            northern_lights: 0.,
            clouds: 0.3,
            light: Light::default(),
            horizon: -0.05,
            ridges: 6,
            steep: 0.4,
            far: Color(0x7088a3),
            near: Color(0x16263a),
            ground: Color(0x1a2a33),
            trees: None,
            mist: 0.5,
            snow: 0.,
            water: None,
            falls: None,
            lamps: Color(0xffb765),
            bright: [Color(0x4dffa6), Color(0xa56bff)],
            stands: None,
            fireworks: 0.,
            floating_lamps: false,
            lanterns: false,
            shape: 0,
        }
    }
}

impl Default for Light {
    fn default() -> Self {
        Self { x: 0.5, y: 0.3, size: 0., glow: 0.4, color: Color(0xffe2b8), lit: 1. }
    }
}
