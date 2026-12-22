use serde::{Deserialize, Serialize};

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
}
