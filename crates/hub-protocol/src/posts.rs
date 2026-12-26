//! Posts: what somebody wants to tell everybody at home or a group, and other homes if they choose to. A post can also be a note on
//! the wall at home, see [`Note`].

use hub_colors::Hue;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, Extra, Talk, WallPhoto, Who};

/// The topic of posts, and their area in the list of what other homes may see.
pub const POSTS: &str = "posts";

/// Characters in a post.
pub const LONGEST_POST: usize = 20_000;

/// Photos and videos in one post.
pub const MOST_IN_A_POST: usize = 200;

/// Characters in a note, which people read in passing.
pub const LONGEST_NOTE: usize = 2_000;

/// Notes on the wall at the same time.
pub const MOST_NOTES: usize = 100;

/// For how many days a note can be put back after it was removed from the wall.
pub const DAYS_NOTES_ARE_KEPT: i32 = 30;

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
    /// Who sees it at home: everybody, or a group.
    #[serde(default)]
    pub audience: Audience,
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
    /// It is a note, and so not among the other posts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Note>,
}

/// What makes a post a note on the wall at home, such as “I'm at the store, back soon”. No other home ever sees it.
/// Everybody at home can remove it from the wall, like a note on the fridge, and put it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Such as `#FFCC00`, usually one of [`COLORS`](crate::colors::COLORS).
    pub color: String,
    /// When it is removed automatically. Nothing if it stays until somebody removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    pub chosen_by: NoteEnd,
    /// Why the assistant chose [`until`](Self::until), in a few words for people.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// Since when it is no longer on the wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<Timestamp>,
    /// Nobody if its time was over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_by: Option<Who>,
}

/// What new notes look like, in this order. Yellow is what people think of first, and those next to each other are easy to
/// tell apart.
const PAPER: [&str; 6] =
    [Hue::Yellow.hex(), Hue::Blue.hex(), Hue::Pink.hex(), Hue::Green.hex(), Hue::Purple.hex(), Hue::Orange.hex()];

/// The color for a new note: one that is not on the wall, or else the one that is there the least.
pub fn free_paper<'a>(used: impl IntoIterator<Item = &'a str>) -> &'static str {
    let used: Vec<&str> = used.into_iter().collect();
    let count = |color: &&str| used.iter().filter(|used| *used == color).count();
    PAPER.into_iter().min_by_key(count).unwrap_or(PAPER[0])
}

/// Who says how long a note stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteEnd {
    /// Whoever wrote it.
    Person,
    Assistant,
    /// The assistant is still reading it.
    Undecided,
}

/// How long a note should stay on the wall.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteStays {
    /// For as long as it makes sense, which the assistant reads from its words. If none reads them, until somebody removes
    /// it.
    #[default]
    Automatically,
    Until(Timestamp),
    UntilRemoved,
}

/// All notes that are on the wall now, the newest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub notes: Vec<Post>,
    /// Whether there is an assistant that reads notes without being asked, and can say how long one stays.
    pub has_assistant: bool,
}

/// It has no homes to choose from, so nobody can send a note to friends by mistake.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewNote {
    /// Chosen by the app, so that sending it twice makes one note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub text: String,
    /// The same as in [`NewPost::photos`].
    #[serde(default)]
    pub photos: Vec<Uuid>,
    /// If this is missing, the hub chooses one that is not on the wall yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub stays: NoteStays,
    /// The same as in [`NewPost::at`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
}

/// What is missing stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangeNote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photos: Option<Vec<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays: Option<NoteStays>,
}

/// The newest posts first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Posts {
    pub posts: Vec<Post>,
    /// Whether there are older ones.
    pub more: bool,
    /// How many there are that whoever asks has not seen, with the notes on the wall.
    pub unseen: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewPost {
    /// Chosen by the app, so that sending it twice makes one post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub text: String,
    /// Everybody at home, or a group.
    #[serde(default)]
    pub audience: Audience,
    /// Photos and videos that the hub has. Those that only the author sees are shared with everybody who sees the post.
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
    pub audience: Option<Audience>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photos: Option<Vec<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homes: Option<Vec<Uuid>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_note_is_easy_to_tell_from_the_others() {
        assert_eq!(free_paper([]), PAPER[0]);
        assert_eq!(free_paper([PAPER[0], PAPER[1]]), PAPER[2]);
        let all_and_one = PAPER.into_iter().chain([PAPER[0]]);
        assert_eq!(free_paper(all_and_one), PAPER[1]);
    }
}
