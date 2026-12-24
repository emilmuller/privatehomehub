//! What `homehub-server install --for-app` says while it puts a hub onto a computer, one JSON object in a line, for the
//! app that asked for it from the same computer or from another one.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    /// What is going on now, in words for people.
    Doing(String),
    /// It runs and has no owner yet. Whoever opens this link does own it from then on, so nobody else may see it.
    New { setup_link: String },
    /// It runs, and was here before with everything that is in it.
    Known,
    /// Why it did not work.
    Failed(String),
}
