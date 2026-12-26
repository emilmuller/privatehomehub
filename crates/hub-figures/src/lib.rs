//! Diagrams and formulas, from their source: Mermaid for diagrams, LaTeX for formulas.
//!
//! The result is an SVG that needs nothing else, so every app can show it, on any screen and in its own colours. There
//! is no browser in this. What cannot be drawn is an error, and the apps show the source then.
//!
//! Formulas are drawn here. What draws diagrams is large, so it is in `hub-diagrams`, and most apps have it only when
//! they need it, as a program that they talk to with [`drawn_by`].

mod drawer;
mod formula;
mod look;
mod markdown;

use serde::{Deserialize, Serialize};

pub use drawer::{DRAWER, Order, Said, drawn_by};
pub use formula::formula;
pub use look::{Look, Series, Words};
pub use markdown::{is_formula, ready};

/// Something that is drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub svg: String,
    /// In the pixels of a normal screen.
    pub width: f32,
    pub height: f32,
    /// How far down the line is that text stands on. For formulas in the middle of a sentence.
    pub baseline: f32,
}
