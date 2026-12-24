use serde::{Deserialize, Serialize};

use crate::Colour;

/// What stands behind the sign-in, and behind Home as long as there is no photo.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
    /// Saturn with its rings, in the light that it has this year.
    Saturn,
    /// Clouds of colored powder in the air.
    Powder(Powder),
    /// A land that somebody described.
    Land(Box<Land>),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Powder {
    /// From the one in front to the one furthest away.
    pub colours: [Colour; 4],
    /// Rather dark, because words lie on it.
    pub behind: Colour,
}

/// A piece of land under a sky: ridges behind each other in the mist, with what grows, stands, falls and glows there.
///
/// Everything can be left out. Amounts go from 0 to 1. Places in the picture go from -1 at the bottom to 1 at the top, and
/// sidewards from -1 to 1. Whoever makes one should keep the left half calm and rather dark, because words lie there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Land {
    /// The sky from above, in the middle, and at the horizon.
    pub sky: [Colour; 3],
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
    /// The colours of the ridges furthest away and closest.
    pub far: Colour,
    pub near: Colour,
    /// What is right in front: grass, sand or snow.
    pub ground: Colour,
    pub trees: Option<Trees>,
    pub mist: f32,
    /// How much snow lies on mountains, trees and roofs.
    pub snow: f32,
    /// How high the water stands in the picture, if there is any. It lies in front and shows everything upside down.
    pub water: Option<f32>,
    pub falls: Option<Falls>,
    /// The colour of windows, candles and lanterns.
    pub lamps: Colour,
    /// Two colours for northern lights, fireworks and flowers.
    pub bright: [Colour; 2],
    pub stands: Option<Stands>,
    pub fireworks: f32,
    /// Lamps of clay on the water.
    pub floating_lamps: bool,
    /// Lanterns of paper that rise into the sky.
    pub lanterns: bool,
    pub flowers: f32,
}

/// The sun or the moon.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Light {
    pub x: f32,
    pub y: f32,
    /// 0 if only its light is to be seen.
    pub size: f32,
    /// How far its light reaches.
    pub glow: f32,
    pub colour: Colour,
    /// How much of a moon is lit. 1 for a sun.
    pub lit: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trees {
    pub kind: Tree,
    /// Every tree has something between these two.
    pub colours: [Colour; 2],
    /// How large they are. 1 is usual.
    pub size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tree {
    Fir,
    Round,
}

/// What falls from the sky or flies around.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Falls {
    pub kind: Falling,
    pub colours: [Colour; 2],
    pub amount: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Falling {
    Snow,
    Petals,
    Leaves,
    Fireflies,
}

/// What people have built there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stands {
    /// Small houses with a church.
    Town,
    /// A palace with domes, like those on the lakes of Rajasthan.
    Palace,
    /// A large fir with lamps and a star.
    DecoratedTree,
}

impl Default for Land {
    fn default() -> Self {
        Self {
            sky: [Colour(0x0d1b33), Colour(0x2f4a72), Colour(0x8fa6bf)],
            stars: 0.,
            northern_lights: 0.,
            clouds: 0.3,
            light: Light::default(),
            horizon: -0.05,
            ridges: 6,
            steep: 0.4,
            far: Colour(0x7088a3),
            near: Colour(0x16263a),
            ground: Colour(0x1a2a33),
            trees: None,
            mist: 0.5,
            snow: 0.,
            water: None,
            falls: None,
            lamps: Colour(0xffb765),
            bright: [Colour(0x4dffa6), Colour(0xa56bff)],
            stands: None,
            fireworks: 0.,
            floating_lamps: false,
            lanterns: false,
            flowers: 0.,
        }
    }
}

impl Default for Light {
    fn default() -> Self {
        Self { x: 0.5, y: 0.3, size: 0., glow: 0.4, colour: Colour(0xffe2b8), lit: 1. }
    }
}
