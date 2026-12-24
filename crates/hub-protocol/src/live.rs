use serde::{Deserialize, Serialize};

use crate::{
    chats::{CHATS, POSITIONS, SIGNALS, Writing},
    meet::GUESTS,
};

/// Something changed on the hub. Sent to every app the moment it happens.
///
/// It never says what it is now. An app that shows it asks again, and gets what its user may see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// What it is about, such as `people`. For what the AI and the calendar keep, these are the names of the tables.
    /// Nothing here means that everything may have changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topics: Option<Vec<String>>,
}

impl Changed {
    pub const EVERYTHING: Self = Self { topics: None };

    /// Whether somebody who shows one of `topics` has to ask again.
    pub fn concerns(&self, topics: &[&str]) -> bool {
        self.topics.as_ref().is_none_or(|changed| changed.iter().any(|topic| topics.contains(&topic.as_str())))
    }

    /// Whether it is only about what people send each other sealed: letters, calls, positions, and that somebody is
    /// writing. The hub cannot open any of it, so nothing that it works out has changed.
    pub fn is_sealed(&self) -> bool {
        let is_sealed = |topic: &String| {
            [CHATS, SIGNALS, POSITIONS, GUESTS].contains(&topic.as_str()) || Writing::from_topic(topic).is_some()
        };
        self.topics.as_ref().is_some_and(|topics| topics.iter().all(is_sealed))
    }
}
