//! What gives the apps their character.
//!
//! A [`Theme`] is a description and not a list of colours for every button: four words about its colours, and what stands
//! behind the sign-in and Home. Each app works out the rest and makes sure that everything can be read. So people and the
//! AI can write one, and it cannot go wrong.

mod builtin;
mod colour;
mod scene;

pub use builtin::builtin;
pub use colour::{Colour, NoColour};
pub use scene::{Falling, Falls, Land, Light, Powder, Scene, Stands, Tree, Trees};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    /// A word for those that come with the app, and an id for those that somebody made.
    pub id: String,
    pub name: String,
    /// What it is like, in a few words.
    #[serde(default)]
    pub about: String,
    /// Without them, everything looks like the system that the app runs on.
    #[serde(default)]
    pub tones: Option<Tones>,
    #[serde(default)]
    pub scene: Scene,
}

/// The colours that all others are made of.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tones {
    /// The frame of a window when the app is dark. A very dark color with a hint of something.
    pub night: Colour,
    /// The same when the app is light. A very light color.
    pub day: Colour,
    /// What can be pressed, what is selected, and what somebody said. The icons go with it.
    pub accent: Colour,
}
