//! What is known about a home. Everything is in metres. Seen from above, x goes to the right and y up, and z is the height.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// The outline of something, seen from above. It closes by itself, and its direction does not matter.
pub type Outline = Vec<Vec2>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Home {
    /// In which direction north is, in degrees against the clock from x.
    pub north: f32,
    /// From the lowest to the highest.
    pub floors: Vec<Floor>,
    pub roofs: Vec<Roof>,
    /// The ground around the house, in pieces that may slope.
    pub ground: Vec<Ground>,
    /// What everything is painted with, by name.
    pub paints: BTreeMap<String, Paint>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Floor {
    pub name: String,
    /// How high its floor is.
    pub level: f32,
    /// From the floor to the ceiling. Under a sloping roof the ceiling follows that where it is lower.
    pub height: f32,
    /// The outside of its outer walls. What is inside it and in no room is wall.
    pub outlines: Vec<Outline>,
    pub rooms: Vec<Room>,
    /// Where it has no floor, such as above the stairs.
    pub holes: Vec<Outline>,
    pub openings: Vec<Opening>,
    pub things: Vec<Thing>,
    pub lamps: Vec<Lamp>,
    /// The paint of the outer walls from outside.
    pub facade: String,
    /// The sides that look different from outside.
    pub sides: Vec<Side>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Room {
    /// Empty for what is closed off, such as a shaft.
    pub name: String,
    /// The inside of its walls. Where two rooms touch each other, there is no wall between them.
    pub corners: Outline,
    pub floor: String,
    pub walls: String,
    pub sides: Vec<Side>,
    pub ceiling: Option<String>,
    /// The paint of the strip along the floor, if there is one.
    pub skirting: Option<String>,
    /// A balcony or terrace: it has a floor but no walls.
    pub outside: bool,
    /// How thick the floor of a balcony is.
    pub thick: f32,
}

/// The wall that is closest to a point has another paint.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Side {
    pub near: Vec2,
    pub paint: String,
}

/// A door, a window, or a gap in the wall.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Opening {
    pub kind: OpeningKind,
    /// Its middle, somewhere in the wall or close to it.
    pub at: Vec2,
    pub wide: f32,
    /// How high it begins and ends above the floor.
    pub from: f32,
    pub to: f32,
    /// How wide the panes are in relation to each other, from left to right as seen from inside.
    pub panes: Vec<f32>,
    pub frame: String,
    /// Where the end of the door is when it stands open. Without it, the door is closed.
    pub open: Option<Vec2>,
    /// The paint of the door itself, if it isn't made of glass.
    pub leaf: Option<String>,
    /// The paint of the board on its lower side that reaches a little into the room.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sill: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningKind {
    #[default]
    Window,
    Door,
    Gap,
    /// A large gate, such as that of a garage.
    Gate,
}

/// A slope of a roof, or a flat one: its corners in order, on the upper side.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Roof {
    pub corners: Vec<Vec3>,
    pub thick: f32,
    pub paint: String,
    /// The paint of its edges and of what one sees from below.
    pub edge: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ground {
    pub corners: Vec<Vec3>,
    pub paint: String,
}

/// Something that stays where it is, such as a kitchen, a bath or stairs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thing {
    /// The middle of its lower side, or of its back if it stands at a wall. The height counts from the floor.
    pub at: Vec3,
    /// In degrees, against the clock. Without it, a thing looks towards -y.
    pub turned: f32,
    #[serde(flatten)]
    pub shape: Shape,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Shape {
    /// How wide, deep and high it is.
    Box {
        size: Vec3,
        paint: String,
        /// How round its upright corners are, such as those of a water heater.
        #[serde(default)]
        round: f32,
    },
    /// Something round, such as a stove: radius and height of its outline, from the bottom to the top.
    Turned {
        outline: Vec<Vec2>,
        paint: String,
        /// Only a part of the way around, from one angle to another in degrees, such as the curved window of a stove.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<[f32; 2]>,
    },
    /// Tubes and pipes through these points.
    Rod {
        along: Vec<Vec3>,
        thick: f32,
        paint: String,
        /// How wide its bends are.
        #[serde(default)]
        bend: f32,
    },
    /// Stairs from their lowest to their highest edge, in straight pieces. `at` counts for all points.
    Stairs {
        from: Vec3,
        to: Vec3,
        wide: f32,
        steps: u32,
        paint: String,
        /// Whether one can look through between the steps.
        #[serde(default)]
        open: bool,
    },
    /// A railing or fence along these points.
    Railing {
        along: Vec<Vec3>,
        high: f32,
        bars: Bars,
        paint: String,
        /// Its bars end at this height instead, such as below a ceiling. Then it has no handrail.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<f32>,
    },
    /// Cupboards with fronts, their back against a wall: `rows` of drawers or doors above each other in every column.
    Cupboards {
        size: Vec3,
        /// How many drawers or doors are above each other, for each column from left to right.
        columns: Vec<u32>,
        paint: String,
        top: Option<String>,
        /// How high it stands above the floor, with a dark base below it.
        #[serde(default)]
        base: f32,
        /// The paint of the handles, if it has any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handles: Option<String>,
    },
    /// It hangs on the wall at its place.
    Toilet { paint: String },
    /// A kitchen sink, a washbasin or a bath: how wide, long and deep its bowl is. Its place is the middle of its upper side.
    /// It is let into what is there, such as a worktop. Without anything there, one sees it from outside too.
    Basin {
        size: Vec3,
        /// How round its corners are.
        #[serde(default)]
        round: f32,
        /// How wide its rim is. Without one, it is below the edge of the worktop.
        #[serde(default)]
        rim: f32,
        paint: String,
        drain: String,
    },
    /// A tap at the back of a sink. A high one is bent like the neck of a swan.
    Tap {
        high: f32,
        /// How far its water is in front of it.
        reach: f32,
        #[serde(default)]
        square: bool,
        paint: String,
    },
    /// A shower on the wall at its place: a large head above, and a small one with a hose.
    Shower {
        high: f32,
        #[serde(default)]
        square: bool,
        paint: String,
    },
    /// The front of an oven on a cupboard, with how wide and high it is.
    Oven { size: Vec2, paint: String, trim: String },
    /// A hob on a worktop, with how wide and deep it is.
    Hob {
        size: Vec2,
        paint: String,
        trim: String,
        /// Whether it has an extractor in its middle.
        #[serde(default)]
        extractor: bool,
    },
    /// A washing machine or a dryer, its back at its place.
    Washer { size: Vec3, paint: String, glass: String, trim: String },
    /// A pane, such as that of a shower or a mirror, standing on its longer side.
    Pane { size: Vec2, paint: String },
    /// A round pane on a wall.
    Disc { radius: f32, paint: String },
}

impl Default for Shape {
    fn default() -> Self {
        Self::Box { size: Vec3::splat(0.1), paint: String::new(), round: 0. }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bars {
    #[default]
    Upright,
    /// Boards with gaps between them.
    Boards,
    /// Boards without gaps.
    Closed,
}

/// Something that shines. A lamp may have several bulbs, such as the spotlights of a hall.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lamp {
    pub name: String,
    pub kind: LampKind,
    /// Where the bulbs are. The height counts from the floor.
    pub at: Vec<Vec3>,
    pub size: f32,
    /// Where it looks when it is on a wall, like [`Thing::turned`].
    pub turned: f32,
    pub paint: String,
    /// How strong it is in relation to an ordinary lamp of a room.
    pub strength: f32,
    /// Whether a ring has buttons inside that one touches, like on a mirror: on and off, how bright, how warm.
    pub buttons: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LampKind {
    /// Flat on the ceiling.
    #[default]
    Ceiling,
    /// In the ceiling, and only shines down.
    Spot,
    /// Spotlights on a bar below the ceiling, from the first bulb to the last.
    Bar,
    /// Hangs down and has a shade that lets no light through.
    Shade,
    /// Hangs down and shines to all sides.
    Ball,
    /// On a wall, and shines up and down.
    Wall,
    /// A ring that shines, such as around a mirror. `at` is its middle.
    Ring,
    /// A strip that shines, such as above a mirror. `at` is its middle.
    Strip,
    /// Stands on the floor and has a shade that is open above and below. `at` is its foot.
    Standing,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paint {
    /// Such as `#a08050`.
    pub colour: String,
    /// For the joints or the grain.
    pub second: Option<String>,
    pub pattern: Pattern,
    /// How large a plank, tile or board is.
    pub size: Vec2,
    /// In degrees, for what lies on the floor.
    pub turned: f32,
    /// From 0 for cloth to 1 for a mirror.
    pub shine: f32,
    /// How much one sees through it.
    pub clear: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    #[default]
    Plain,
    /// Planks or parquet.
    Wood,
    Tiles,
    /// Boards beside each other with a joint, upright on a wall.
    Boards,
    /// Panels above each other.
    Panels,
    RoofTiles,
    Concrete,
    Grass,
}
