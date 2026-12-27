//! Who can see something, and where it is kept, so that nobody has to guess.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Audience, Person,
    ai::AiChoice,
    changes::How,
    homes::{OpenLink, SharedWith},
    search::Named,
};

/// Something that the assistant has saved, changed or deleted, wherever in the hub it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    /// The part of the hub that keeps it, such as `files`. Together with the id it says which thing it is.
    pub source: String,
    pub id: Uuid,
    /// What it is, such as `event`, or whatever the assistant made up.
    pub kind: String,
    pub name: String,
    /// Where it is, such as the name of a calendar or a folder. Empty if that says nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub within: String,
    pub how: How,
    /// Who could see it right afterwards. Ask the hub for who can now, see [`Standing`].
    pub audience: Audience,
    /// Who could see it before, if others can now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Audience>,
}

impl Saved {
    pub fn named(&self) -> Named {
        Named { source: self.source.clone(), id: self.id }
    }

    /// Several steps can do something to the same thing, and people only want to know what came of it.
    pub fn add_to(self, all: &mut Vec<Self>) {
        let Some(at) = all.iter().position(|one| (&one.source, one.id) == (&self.source, self.id)) else {
            return all.push(self);
        };
        let known = &all[at];
        let how = match (known.how, self.how) {
            // Nobody has seen it.
            (How::Added, How::Deleted) => {
                all.remove(at);
                return;
            }
            (How::Added, _) => How::Added,
            (_, last) => last,
        };
        let before = known.before.or(self.before.or((known.audience != self.audience).then_some(known.audience)));
        let before = before.filter(|before| how != How::Added && *before != self.audience);
        all[at] = Self { how, before, ..self };
    }
}

/// How something is right now. What is gone, or not for whoever asks any more, has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    #[serde(flatten)]
    pub which: Named,
    pub name: String,
    pub audience: Audience,
    /// Other homes that can see it, also because of what it is in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<Uuid>,
    /// Whether anybody with a link can open it, also because of what it is in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_link: bool,
    /// How many things are attached to it that whoever asks can see.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attachments: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// Everything about who can see one thing and where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Access {
    #[serde(flatten)]
    pub which: Named,
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub within: String,
    pub audience: Audience,
    /// Where to change that, see [`crate::homes::Sharing`]. `None` if nobody can from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_as: Option<SharedAs>,
    /// Other homes that can see it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<SeenElsewhere>,
    /// Links with which anybody can open it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<SeenByLink>,
    /// `None` if there is no assistant in this home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant: Option<AssistantMay>,
    /// Apps of whoever asks that can read it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppMay>,
    pub kept: Kept,
    /// Who added it. `None` if nobody wrote that down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<Added>,
}

/// By which name a thing can be shown to others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedAs {
    pub area: String,
    pub item: String,
    /// Whether whoever asks can change who sees it.
    pub can_move: bool,
    /// Why they can't hide it from anyone who sees it now, see [`crate::homes::Sharing::why_stays`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_stays: Option<String>,
    /// Why no other home can see it, if that is so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

/// Another home that can see something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenElsewhere {
    #[serde(flatten)]
    pub with: SharedWith,
    /// What it is in that they can see, such as its calendar. `None` if somebody has shared the thing itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Through>,
}

/// A link that opens something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenByLink {
    #[serde(flatten)]
    pub link: OpenLink,
    /// What the link is for, if that is something that it is in, such as an album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Through>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Through {
    pub area: String,
    pub item: String,
    /// Empty if it has none.
    pub name: String,
}

/// What the assistant can do with something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantMay {
    /// It never gets to see what people hide from it.
    pub can_read: bool,
    /// Who runs the models that it can use, such as `Anthropic`. What it reads goes there. Those at home are left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent_to: Vec<String>,
    /// Whether it also looks at this without being asked. `None` if it never does with things of this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unasked: Option<Unasked>,
}

/// What people have allowed for all things of one kind that the same people can see, see [`crate::ai::AiMaySee`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unasked {
    Off,
    /// By this model.
    On(AiChoice),
}

/// An app that somebody has connected to the hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppMay {
    pub id: Uuid,
    pub name: String,
    pub can_write: bool,
}

/// Where something is, and who could get at it there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub place: KeptIn,
    /// The copies that the hub makes of everything. They are always encrypted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backups: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "in", rename_all = "snake_case")]
pub enum KeptIn {
    /// In a database on the computer of the hub. Only those who can see it can open the database, and whoever has full
    /// access to that computer.
    Database,
    /// A file, encrypted with a key for those who can see it. `place` says where, if that is not on the hub.
    Files {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<String>,
    },
    /// Only the devices of the people in a chat can open it. The hub cannot.
    Devices,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    /// Who did it, or for whom the assistant did.
    pub by: Option<Person>,
    pub by_assistant: bool,
    pub at: Timestamp,
}

/// Who gets to see something: people at home, other homes, and whoever has a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    pub audience: Audience,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<Uuid>,
    /// Whether anybody with a link can open it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_link: bool,
}

impl Reach {
    /// Only these people at home.
    pub fn at_home(audience: Audience) -> Self {
        Self { audience, homes: Vec::new(), by_link: false }
    }
}

/// Something that somebody is about to show to others. The AI has a look at whether that fits, before it goes out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutToShare {
    /// What it is, such as `post`.
    pub kind: String,
    /// All that they wrote, or what the thing is called.
    pub text: String,
    /// Photos and files that go along.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Uuid>,
    pub reach: Reach,
    /// Whether it could also be for some of the people at home.
    #[serde(default)]
    pub for_some: bool,
    /// Whether it could also be for nobody else. A post, for instance, is always for somebody.
    #[serde(default)]
    pub for_nobody: bool,
    /// What else could be done with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instead: Vec<Instead>,
}

/// Another thing to do with something than to share it that way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instead {
    /// By which whoever offers it knows it again, such as `wall`.
    pub id: String,
    /// The words on the button, such as “Add to wall instead”.
    pub label: String,
    /// When that is better, for the AI.
    pub about: String,
}

/// What the AI thinks of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// `None` if it fits, or if nobody can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doubt: Option<Doubt>,
}

/// Why something may not be meant for these people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doubt {
    /// By which the hub knows what it asked, when it hears what they chose.
    pub id: Uuid,
    /// One sentence for whoever shares it.
    pub reason: String,
    pub better: Better,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Better {
    /// Fewer people.
    Reach(Reach),
    /// One of [`AboutToShare::instead`].
    Instead { id: String },
}

/// What somebody chose after a [`Doubt`]. The AI does not ask again about what was right. Whoever only goes back to it has
/// not chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterDoubt {
    /// It was right the way it was.
    AsItWas,
    Better,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn they_read_like_this() {
        let id = Uuid::nil();
        let saved = Saved {
            source: "home".into(),
            id,
            kind: "event".into(),
            name: "Dentist".into(),
            within: String::new(),
            how: How::Added,
            audience: Audience::Home,
            before: None,
        };
        let written = json!({ "source": "home", "id": id, "kind": "event", "name": "Dentist", "how": "added", "audience": "home" });
        assert_eq!(serde_json::to_value(&saved).unwrap(), written);
        let better = Better::Reach(Reach::at_home(Audience::Home));
        assert_eq!(serde_json::to_value(&better).unwrap(), json!({ "is": "reach", "audience": "home" }));
        let place = Kept { place: KeptIn::Database, backups: vec![] };
        assert_eq!(serde_json::to_value(&place).unwrap(), json!({ "place": { "in": "database" } }));
    }
}
