//! What people work on for longer with the AI: a trip, a move, a website. A project has its own conversations, and in all
//! of them the AI knows what the project is about and what belongs to it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, ai::Computer};

/// The topics of [`crate::Changed`] that say that projects are different now, besides
/// [`AiEvent::ProjectsChanged`](crate::ai::AiEvent::ProjectsChanged).
pub const TOPICS: &[&str] = &["projects", "project_things"];

/// A project, the way one person has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    /// One emoji. Empty if nothing fits the name and nobody chose one.
    #[serde(default)]
    pub icon: String,
    /// What the AI has to know in every conversation of the project.
    #[serde(default)]
    pub about: String,
    /// Who has it. The conversations are still everybody's own.
    pub audience: Audience,
    /// The person who made it. Nobody else can delete it or decide who has it.
    pub made_by: Option<Uuid>,
    /// The folder on this person's computer in which the AI works in this project. Everybody has another one.
    pub computer: Option<Computer>,
    /// The other computers that the AI uses for it as well, one folder on each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_on: Vec<Computer>,
    /// This person is done with it for now.
    #[serde(default)]
    pub archived: bool,
    pub created_at: Timestamp,
}

impl Project {
    /// Whether this person may delete it, and decide who has it.
    pub fn belongs_to(&self, person: Uuid) -> bool {
        self.audience == Audience::Private || self.made_by.is_none_or(|maker| maker == person)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewProject {
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub about: String,
    pub audience: Audience,
    /// A folder on the computer that the app runs on.
    #[serde(default)]
    pub computer: Option<Computer>,
}

impl Default for NewProject {
    fn default() -> Self {
        let [name, icon, about] = <[String; 3]>::default();
        Self { name, icon, about, audience: Audience::OF_NEW, computer: None }
    }
}

/// Fields that are missing stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audience: Option<Audience>,
    /// Only the app on that computer can choose a folder there. An empty one ends the work on a computer, which any app can
    /// do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer: Option<Computer>,
    /// Another computer that the AI uses for it as well, and how freely. An empty folder ends that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub also_on: Option<Computer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

impl ProjectChange {
    /// What an app shows until the hub says it too.
    pub fn apply_to(&self, known: &mut Project) {
        let Self { name, icon, about, audience, computer, also_on, archived } = self.clone();
        known.name = name.unwrap_or(std::mem::take(&mut known.name));
        known.icon = icon.unwrap_or(std::mem::take(&mut known.icon));
        known.about = about.unwrap_or(std::mem::take(&mut known.about));
        known.audience = audience.unwrap_or(known.audience);
        known.archived = archived.unwrap_or(known.archived);
        if let Some(computer) = computer {
            known.computer = Some(computer).filter(|computer| !computer.folder.is_empty());
        }
        if let Some(place) = also_on {
            place.put_among(&mut known.also_on);
        }
    }
}

/// Something that belongs to a project: a file, a photo, an event, a person, or whatever else the hub knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectThing {
    pub id: Uuid,
    /// Such as `file` or `event`.
    pub kind: String,
    pub name: String,
    /// Who sees it, which can be fewer people than those who have the project.
    pub audience: Audience,
}

/// The ids of things that belong to a project from now on.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddThings {
    pub things: Vec<Uuid>,
}
