//! What programs do with the app itself, such as sending a message or adding an event: `use("name", { … })`.
//!
//! The parts and the database are not all there is. Whatever the assistant can do for somebody, and with that whatever people
//! do in the app themselves, a program can do for them as well, and nobody has to add it here first. What there is and who has
//! to say yes to it is up to the assistant, which gives a [`Uses`] to whoever runs a program. Here is only when it happens:
//!
//! - What only looks something up answers at once, also while a page is drawn.
//! - What changes something needs a press. It happens when the action is through, and before anything that the action wrote
//!   stays. If somebody has to say yes first, nothing at all has happened, and the same press comes again with their answer.
//!
//! It is always done for whoever presses, and by what they may do. A program from another home has none of this, and nobody in
//! another home can press it.

use futures::future::BoxFuture;
use hub_protocol::{Audience, screens::Question};
use serde::Deserialize;
use serde_json::{Map, Value};

/// Something to do or to look up.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Use {
    /// What the assistant calls it.
    pub name: String,
    #[serde(default)]
    pub input: Map<String, Value>,
    /// What it is, in a few words for people.
    #[serde(default)]
    pub title: Option<String>,
}

/// Who wrote it into a program, by those who have the program or the element. Only what belongs to somebody alone comes from
/// their own assistant.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub by: Audience,
    pub what: Use,
}

/// What looking something up came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Answer(Value),
    /// It changes something, so it needs a press.
    Changes,
    /// There is nothing with this name, for whoever wrote the program.
    Nothing(String),
}

/// Errors are words for people, or for the assistant while it tries a program out.
pub trait Uses: Send + Sync {
    fn look<'a>(&'a self, asked: &'a Asked) -> BoxFuture<'a, Result<Found, String>>;

    /// Whether all of this can be done, and what somebody has to say yes to first, unless they have.
    fn question<'a>(&'a self, all: &'a [Asked]) -> BoxFuture<'a, Result<Option<Question>, String>>;

    /// Does it.
    fn go<'a>(&'a self, asked: &'a Asked) -> BoxFuture<'a, Result<(), String>>;
}
