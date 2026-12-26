//! Finds things by their words and by what they mean.
//!
//! What the same people may see stands on one [`Shelf`]: a folder of its own, with words, meanings and numbers about how
//! rare a word is that come from nothing else. So whoever searches can only open the shelves they may see, and there is
//! nothing to filter afterwards, which is where other searches give away what they hide: even how a hit is ranked would
//! tell which words are in somebody else's letters.
//!
//! - **Words** are found with BM25, whole and in groups of four letters. The groups find a word inside of a longer one,
//!   other forms of it and small mistakes, in every language that is written with letters.
//! - **Meanings** come from a [`Model`], which the caller brings along. New things are found by their words at once, and
//!   by their meaning as soon as the model has read them.
//! - [`search`] puts both together, on a scale that is the same for every shelf and every question, so that weak hits can
//!   be left out instead of filling the list.
//!
//! It knows nothing about people, the hub or where things come from, so an app can use it for what only its device can
//! read.

mod center;
mod common;
mod fold;
mod meanings;
mod pieces;
mod rank;
mod shelf;
mod shown;
mod words;

use std::{borrow::Cow, ops::Range};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use center::{Center, Centered, PAIRS, Pair};
pub use common::is_common;
pub use fold::{Folded, grams};
pub use meanings::Model;
pub use rank::{Weights, search, search_with};
pub use shelf::{Name, Shelf};

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("the index cannot be used: {0}")]
    Words(#[from] tantivy::TantivyError),
    #[error("the index cannot be read or written: {0}")]
    Book(#[from] redb::Error),
    #[error("a file of the index cannot be used: {0}")]
    File(#[from] std::io::Error),
    #[error("the model for meanings does not work: {0}")]
    Model(String),
}

pub type Result<T, E = SearchError> = std::result::Result<T, E>;

/// Which thing it is, for whoever put it there.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key {
    /// The part of the hub that it comes from, such as `calendar`.
    pub source: Cow<'static, str>,
    pub id: Uuid,
}

impl Key {
    pub fn new(source: impl Into<Cow<'static, str>>, id: Uuid) -> Self {
        Self { source: source.into(), id }
    }

    /// The source cannot have a slash in its name.
    fn to_text(&self) -> String {
        format!("{}/{}", self.source, self.id)
    }

    fn from_text(text: &str) -> Option<Self> {
        let (source, id) = text.split_once('/')?;
        Some(Self::new(source.to_owned(), id.parse().ok()?))
    }
}

/// Something that can be found.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    pub key: Key,
    /// Another number whenever something about it is different.
    pub version: u64,
    /// Such as `event` or `mail`.
    pub kind: Cow<'static, str>,
    pub title: String,
    /// In a few words, where it belongs and what goes for all of it, such as the name of the calendar or who wrote it.
    pub within: String,
    /// What is in it, in the order in which people read it.
    pub parts: Vec<Part>,
    /// When it happened or will happen.
    pub at: Option<Timestamp>,
    /// Words that nobody finds it by, for [`Question::without`].
    pub labels: Vec<Cow<'static, str>>,
    /// Ids of what it has to do with, such as who is in it and the album it belongs to, for [`Question::with`]. Its own
    /// always counts as well.
    pub with: Vec<Uuid>,
}

/// A page, a comment, or simply the text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// What this part is called, or who wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Which page it is, counted from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// For whoever opens it at this part, such as the id of a comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    /// It says nothing about what the thing is about, such as who got a mail, or who is in a photo that has no name. Its
    /// words are found, and no model reads it, because to a model every text means something, however little it says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_words: bool,
    pub text: String,
}

impl From<String> for Part {
    fn from(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}

/// What somebody looks for.
#[derive(Debug, Clone, Default)]
pub struct Question<'a> {
    pub text: &'a str,
    /// Only these kinds. All of them if there are none.
    pub kinds: &'a [&'a str],
    pub from: Option<Timestamp>,
    pub until: Option<Timestamp>,
    /// Only what has to do with one of the ids in each of these, such as a folder and those that are in it.
    pub with: &'a [Vec<Uuid>],
    /// Leaves out everything with one of these labels.
    pub without: &'a [&'a str],
    /// Leaves out everything from these parts of the hub, see [`Key::source`].
    pub without_sources: &'a [&'a str],
    /// Leaves these out, because somebody has them in front of them.
    pub except: &'a [Key],
    /// Leaves out so many of the best, because somebody has seen them already.
    pub skip: usize,
    pub most: usize,
    /// Shows most of the piece that fits, and not only the lines around the words.
    pub is_long: bool,
    /// What somebody else found who can look at pictures, for instance: the shelf it stands on, and how well it fits from 0
    /// to 1.
    pub suggested: &'a [(usize, Key, f32)],
    /// The last word may not be complete, because somebody is still typing.
    pub is_typing: bool,
    /// The newest first, instead of what fits best. Only what fits well is there then.
    pub is_newest_first: bool,
}

/// A page of what was found, the best first. When there is a lot from one place, such as an album with the name that
/// somebody looks for, most of that comes after everything else.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits {
    pub hits: Vec<Hit>,
    /// How many there are on all pages.
    pub total: usize,
}

/// Something that was found.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Which of the shelves it stands on.
    pub shelf: usize,
    pub key: Key,
    pub kind: String,
    pub title: String,
    pub within: String,
    pub at: Option<Timestamp>,
    pub labels: Vec<String>,
    /// The part that fits best, with the text cut to what is around the words.
    pub part: Part,
    /// Where the words of the question are in the text of the part.
    pub marks: Vec<Range<usize>>,
    /// The whole piece as a model reads it, with what it is a piece of.
    pub whole: String,
    /// From 0 to 1. The same number is about as good for every question.
    pub score: f32,
    /// How much of the question is there as words, and how close the meaning is.
    pub words: f32,
    pub meaning: f32,
}
