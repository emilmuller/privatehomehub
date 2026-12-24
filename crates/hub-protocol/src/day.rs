//! One person's day at a glance.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::notices::{Notice, Thing};

/// What changes when there are better words for a day. What a day is made from has topics of its own.
pub const DAY: &str = "day_words";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Which one it is about: today, or tomorrow when nothing is left of today.
    pub date: Date,
    pub brief: Brief,
    /// What is the matter in the days ahead, the most important first.
    pub notices: Vec<Notice>,
}

/// A day in one or two sentences.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Brief {
    /// Stands for everything it is based on. While it is the same, another wording says nothing new, so an app that shows
    /// one already keeps it: nobody likes words that change under their eyes.
    pub facts: String,
    pub pieces: Vec<Piece>,
}

/// Some words of a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub text: String,
    /// What these words are about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<Thing>,
}

impl Brief {
    /// Only the words.
    pub fn text(&self) -> String {
        self.pieces.iter().map(|piece| piece.text.as_str()).collect()
    }
}
