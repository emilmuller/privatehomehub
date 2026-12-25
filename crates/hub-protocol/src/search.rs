//! Looking for anything in the hub, whichever part of it keeps it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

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
    /// Only this person can see it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// It is their own, and the assistant keeps it from others too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// How good it is, from 0 to 1.
    pub score: f32,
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
