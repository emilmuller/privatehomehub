//! What is good to know about each person, such as a personal number, a blood type or a shoe size.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Audience;

/// The topic of these, which is also their table in the databases.
pub const FACTS: &str = "facts";

/// One thing to know about somebody. Whoever is not in the audience cannot tell that it exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    /// The hub gives a new one its own.
    #[serde(default)]
    pub id: Uuid,
    #[serde(default)]
    pub audience: Audience,
    /// The person.
    pub about: Uuid,
    /// What it is, such as “Personal number”.
    pub name: String,
    /// Can have several lines.
    pub value: String,
    /// What it belongs to, such as “Health”. Can be empty.
    #[serde(default)]
    pub category: String,
}

impl Fact {
    pub const LONGEST_NAME: usize = 80;
    pub const LONGEST_VALUE: usize = 4000;
    pub const LONGEST_CATEGORY: usize = 40;
}
