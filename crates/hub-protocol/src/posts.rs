//! Posts: what somebody wants to tell everybody at home, and other homes if they choose to.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Extra, Talk, WallPhoto, Who};

/// The topic of posts, and their area in the list of what other homes may see.
pub const POSTS: &str = "posts";

/// Characters in a post.
pub const LONGEST_POST: usize = 20_000;

/// Photos and videos in one post.
pub const MOST_IN_A_POST: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub id: Uuid,
    pub author: Who,
    pub text: String,
    pub photos: Vec<WallPhoto>,
    /// What else is in a post of another home that has more features than this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<Extra>,
    pub at: Timestamp,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    /// The other homes that see it. Empty for a post from another home, which does not say who else does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<Uuid>,
    /// Whether whoever asks wrote it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_mine: bool,
    /// It came after they last looked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_new: bool,
    pub talk: Talk,
}

/// The newest posts first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Posts {
    pub posts: Vec<Post>,
    /// Whether there are older ones.
    pub more: bool,
    /// How many there are that whoever asks has not seen.
    pub unseen: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewPost {
    /// Chosen by the app, so that sending it twice makes one post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub text: String,
    /// Photos and videos that the hub has. Those that only the author sees are shared with everybody at home by this.
    #[serde(default)]
    pub photos: Vec<Uuid>,
    /// Other homes that see it too.
    #[serde(default)]
    pub homes: Vec<Uuid>,
    /// When it was written, for one that people bring along from somewhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
}

/// What is missing stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangePost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photos: Option<Vec<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homes: Option<Vec<Uuid>>,
}
