use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// The colours and letters of the app that shows a diagram. Colours are written such as `#1a1a1a`, without holes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Look {
    pub is_dark: bool,
    /// The first of these that there is.
    pub fonts: Vec<String>,
    pub mono_font: String,
    /// In pixels.
    pub size: u16,
    /// What it lies on. It is not painted.
    pub ground: String,
    pub text: String,
    pub quiet_text: String,
    pub box_fill: String,
    pub group_fill: String,
    /// For what stands out, such as a question that somebody has to answer.
    pub strong_fill: String,
    pub edge: String,
    pub arrow: String,
    pub guide: String,
    /// For things that have to be told apart.
    pub series: Vec<Series>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Series {
    pub line: String,
    pub fill: String,
}

/// Words of a diagram, as an SVG would name how they look.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Words<'a> {
    pub text: Cow<'a, str>,
    pub family: Cow<'a, str>,
    pub size: f32,
    pub weight: Cow<'a, str>,
    pub style: Cow<'a, str>,
}
