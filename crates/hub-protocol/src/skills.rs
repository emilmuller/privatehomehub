//! Skills and instructions that others wrote, on their way into the hub.
//!
//! Somebody pastes a link, a text, or chooses a file ([`LookForSkills`]), looks at everything that is in there
//! ([`Package`]) and picks what they want ([`AddSkills`]). From then on it is a page of a wiki like every other. For
//! another program, a skill is a folder again ([`SkillFolder`]).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Audience, connectors::Offer, wiki::WikiFileCopy};

/// The links of the skills that come with the hub begin like this. People can read them there and see what has changed. The
/// hub has them itself, so it works without the internet.
pub const INCLUDED: &str = "https://github.com/emilmuller/privatehomehub/tree/main/crates/hub-skills/included/";

/// What somebody pasted: the link of a skill, of a repository or of a website, a command from some instructions, or the
/// text of a skill itself. Or a word to search for. Nothing for all that the hub knows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LookForSkills {
    pub text: String,
}

/// What the hub has found for a text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FoundSkills {
    /// What the link leads to.
    #[serde(default)]
    pub package: Option<Package>,
    /// What has the word in it that somebody searched for.
    #[serde(default)]
    pub leads: Vec<Lead>,
}

/// Something that somebody could look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lead {
    pub name: String,
    pub about: String,
    /// Look for this to open it.
    pub link: String,
    /// Whose it is: a domain, or an account at GitHub.
    pub publisher: String,
    /// Many skills together, and not one.
    #[serde(default)]
    pub is_collection: bool,
    /// One of the wikis that this person sees has it.
    #[serde(default)]
    pub is_added: bool,
}

/// What was found. The hub keeps it for a while, so that somebody can read it first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub about: Option<String>,
    /// Where it is from, to open in a browser. Nothing if somebody pasted it or chose a file.
    #[serde(default)]
    pub link: Option<String>,
    /// Whose it is: a domain, or an account at GitHub.
    #[serde(default)]
    pub publisher: Option<String>,
    /// Which one of several it is.
    #[serde(default)]
    pub version: Option<String>,
    pub skills: Vec<SkillOffer>,
    #[serde(default)]
    pub instructions: Vec<InstructionsOffer>,
    /// Servers that go with it. They are added like every other connector.
    #[serde(default)]
    pub servers: Vec<Offer>,
    /// What the hub can't use, in words for people.
    #[serde(default)]
    pub left_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillOffer {
    /// Its folder in the package.
    pub path: String,
    pub name: String,
    /// What it does and when the assistant uses it.
    pub about: String,
    /// What the assistant reads then.
    pub text: String,
    #[serde(default)]
    pub license: Option<String>,
    /// What it needs, in the words of whoever wrote it.
    #[serde(default)]
    pub needs: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// The assistant only uses it when somebody asks for it.
    #[serde(default)]
    pub is_only_on_request: bool,
    /// What else stands at the top of its `SKILL.md`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub head: Map<String, Value>,
    /// What else is in its folder.
    #[serde(default)]
    pub files: Vec<FileOffer>,
    /// What to look at twice, in words for people.
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOffer {
    /// Where it is in the folder of its skill.
    pub path: String,
    pub size: u64,
    /// A program that the assistant can run.
    #[serde(default)]
    pub is_program: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionsOffer {
    /// The file in the package.
    pub path: String,
    pub name: String,
    pub text: String,
    /// What the work has to be about for them to apply. They always apply if there is nothing.
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// What somebody picked from a [`Package`], by the paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddSkills {
    pub paths: Vec<String>,
    #[serde(default = "private")]
    pub audience: Audience,
}

fn private() -> Audience {
    Audience::Private
}

/// A page of a wiki that somebody has added this way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedSkill {
    pub page: Uuid,
    pub name: String,
    /// What this has changed.
    #[serde(default)]
    pub how: Adding,
}

/// Whoever adds something again from the same place gets the newer one, and no second page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Adding {
    #[default]
    New,
    /// There was an older one. What people and the assistant have changed on its page stays.
    Updated,
    /// Nothing is different.
    Same,
}

/// A skill the way other programs take it: a folder with a `SKILL.md` and everything that belongs to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFolder {
    /// What the folder is called. The skill has the same name.
    pub name: String,
    /// The `SKILL.md` first.
    pub files: Vec<WikiFileCopy>,
}
