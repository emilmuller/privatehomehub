//! Looking for anything in the hub, whichever part of it keeps it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Audience;

/// What somebody looks for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    pub text: String,
    /// Only these kinds, such as `event` or `mail`. All of them if there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// Ids of people, albums, folders or anything else that it has to do with, all of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<Uuid>,
    /// Only what happens or was written in this time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// How many of the best to leave out, because somebody has seen them.
    #[serde(skip_serializing_if = "is_zero")]
    pub skip: u32,
    pub most: u32,
    /// Longer texts, for whoever cannot open what was found as easily as a person.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_long: bool,
    /// The last word may not be complete, and the answer has to be quick.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_typing: bool,
    /// The newest first, instead of the best.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_newest_first: bool,
    /// Only what can be a source on a page of the wiki that these people read: all of them can see it, the assistant may
    /// read it, and did not write it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_for: Option<Audience>,
}

fn is_zero(number: &u32) -> bool {
    *number == 0
}

/// A page of what was found, the best first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Finds {
    pub finds: Vec<Found>,
    /// How many there are on all pages.
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// The part of the hub that keeps it, such as `files`. Together with the id it says which thing it is.
    pub source: String,
    pub id: Uuid,
    /// What it is, such as `event`.
    pub kind: String,
    pub title: String,
    /// Where it belongs, such as the name of the calendar, or who wrote it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub within: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
    /// The page of a document, counted from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// What this part of it is called, or who wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The id of this part, such as the message in a conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<Uuid>,
    /// The words around what was found.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Where in the text the words of the question are, as bytes from and to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<(u32, u32)>,
    #[serde(default)]
    pub audience: Audience,
    /// Not everybody at home can see it, and the assistant keeps it from the others too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// How good it is, from 0 to 1.
    pub score: f32,
}

/// Asks how well each of these things fits to what somebody looks for. The hub does not keep them: an app looks through its
/// own pages with that. The answers can be compared with [`Found::score`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Closest {
    pub text: String,
    /// All that each of them is called.
    pub among: Vec<Vec<String>>,
}

/// Asks for one thing, which another part of the hub or a search has named.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Named {
    /// The part of the hub that keeps it, as in [`Found::source`].
    pub source: String,
    pub id: Uuid,
}

impl Named {
    fn of(source: &str, id: Uuid) -> Self {
        Self { source: source.into(), id }
    }

    /// Everything in the databases of the home, which is most of what there is: events, people, contacts, lists and
    /// whatever the assistant has made up.
    pub fn thing(id: Uuid) -> Self {
        Self::of("home", id)
    }

    /// A photo, file, folder or album.
    pub fn file(id: Uuid) -> Self {
        Self::of("files", id)
    }

    pub fn post(id: Uuid) -> Self {
        Self::of("posts", id)
    }

    pub fn mail(id: Uuid) -> Self {
        Self::of("mail", id)
    }

    pub fn wiki_page(id: Uuid) -> Self {
        Self::of("wiki", id)
    }

    pub fn memory(id: Uuid) -> Self {
        Self::of("memos", id)
    }

    /// Of somebody with the assistant.
    pub fn conversation(id: Uuid) -> Self {
        Self::of("conversations", id)
    }
}

/// Everything that the hub can tell about one thing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Without a text.
    pub about: Found,
    /// In the order in which people read them.
    pub parts: Vec<EntryPart>,
}

/// A page of a document, a comment, or a column of a row in the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryPart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub text: String,
}

/// Which models the search uses. The owner chooses them for the whole hub.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchModels {
    pub embedding: EmbeddingModel,
    /// Reads the best hits again to put them in a better order. Nobody does it when empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reranker: Option<ModelServer>,
}

/// Reads what texts mean, so that they are found in other words and languages too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingModel {
    /// Only words are found.
    Off,
    /// Runs on the hub, also on a small one.
    #[default]
    Small,
    /// Runs on the hub, needs more of it, and finds more.
    Large,
    Server(ModelServer),
}

/// A model that a program at home runs, such as llama.cpp or Ollama.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelServer {
    /// Such as `http://192.168.1.20:11434/v1`.
    pub address: String,
    /// What the program calls it. Empty when only asking which ones there are.
    pub model: String,
    /// Only ever sent to the hub. When reading the settings this is empty and `has_key` tells whether there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_key: bool,
}

impl std::fmt::Debug for ModelServer {
    /// Leaves out the key, so that it cannot end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelServer")
            .field("address", &self.address)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// The models of the search and how they are doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchStatus {
    pub models: SearchModels,
    pub stage: SearchStage,
    /// Why the embedding model does not work right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Why the reranker does not work right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reranker_problem: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchStage {
    #[default]
    Off,
    /// How much of the model is there, from 0 to 1.
    Downloading(f32),
    /// The model reads everything. Until it is done, the one before it answers, or only words are found.
    Indexing {
        done: u64,
        total: u64,
    },
    Ready,
}
