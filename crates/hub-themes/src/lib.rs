//! What gives the apps their character.
//!
//! A [`Theme`] is a description and not a list of colors for every button: three tones, and what stands behind the
//! sign-in and Home. Each app works out the rest and makes sure that everything can be read.

mod builtin;
mod color;
mod scene;
mod year;

pub use builtin::{get, themes};
pub use color::Color;
pub use scene::{Falling, Falls, Land, Light, Scene, Stands, Tree, Trees};
pub use year::{Choice, Days, Holiday, Season, When, Year};

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// It is kept in databases, so it stays the same.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is like, in a few words.
    pub about: &'static str,
    /// Without them, everything looks like the system that the app runs on.
    pub tones: Option<Tones>,
    pub scene: Scene,
    /// When it takes the place of the usual one, for whoever wants that.
    pub when: Option<When>,
}

/// The colors that all others are made of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tones {
    /// The frame of a window when the app is dark. A very dark color with a hint of something.
    pub night: Color,
    /// The same when the app is light. A very light color.
    pub day: Color,
    /// What can be pressed, what is selected, and what somebody said. The icons go with it.
    pub accent: Color,
}
