//! Draws diagrams and formulas from their source: Mermaid for diagrams, LaTeX for formulas.
//!
//! The result is an SVG that needs nothing else, so every app can show it, on any screen and in its own colours. There
//! is no browser in this. What cannot be drawn is an error, and the apps show the source then.

mod diagram;
mod formula;
mod markdown;

pub use diagram::{Look, Series, Words, diagram};
pub use formula::formula;
pub use markdown::{is_formula, ready};

/// Something that is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub svg: String,
    /// In the pixels of a normal screen.
    pub width: f32,
    pub height: f32,
    /// How far down the line is that text stands on. For formulas in the middle of a sentence.
    pub baseline: f32,
}
