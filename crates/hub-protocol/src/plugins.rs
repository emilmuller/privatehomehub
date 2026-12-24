//! Plugins: small programs that connect the hub with something else, such as Home Assistant.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::screens::Choice;

/// The topic that changes whenever a plugin does.
pub const PLUGINS: &str = "plugins";

/// What somebody types or chooses, by the name of the setting.
pub type Given = BTreeMap<String, String>;

/// What the owner of a hub sees of its plugins.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plugins {
    /// Those that come with the hub.
    pub offers: Vec<Offer>,
    /// Those that are in use, the oldest first.
    pub added: Vec<Plugin>,
}

/// What a plugin says about itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub name: String,
    /// The name of an icon in `hub-icons`.
    pub icon: String,
    /// What it is good for, in one sentence.
    pub about: String,
    pub settings: Vec<Setting>,
    /// The services on the internet that it talks to, besides the addresses that somebody enters.
    pub reaches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub key: String,
    #[serde(flatten)]
    pub about: About,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub id: Uuid,
    #[serde(flatten)]
    pub about: About,
    /// What it is connected to, in its own words.
    pub account: Option<String>,
    /// Built for this home by its AI.
    pub made_here: bool,
    pub paused: bool,
    pub state: PluginState,
    /// The devices it brought.
    pub devices: u32,
    /// What is set. Of secrets only that there are some.
    pub given: Given,
    /// The names of its secrets that are kept.
    pub secrets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum PluginState {
    /// Somebody has to enter something first.
    Unfinished,
    Starting,
    Working,
    /// The hub tries again by itself, but somebody may have to help.
    Trouble {
        why: String,
        /// A mistake in the program, which nobody but whoever wrote it can do something about.
        broken: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: SettingKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Where to find it, if that is not obvious.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default)]
    pub optional: bool,
    /// Only for signing in. It is forgotten right afterwards.
    #[serde(default)]
    pub once: bool,
    /// Another way for the few who need it. It is only shown to whoever asks for it, or when the plugin does.
    #[serde(default)]
    pub more: bool,
    /// For [`SettingKind::Choice`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    #[default]
    Text,
    /// Where something is, at home or on the internet. The plugin may talk to it.
    Address,
    /// A password or a key. Nobody can read it afterwards, and the program never sees it.
    Secret,
    Choice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPlugin {
    /// [`Offer::key`]
    pub key: String,
    #[serde(default)]
    pub given: Given,
}

/// What is left out stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangePlugin {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub given: Option<Given>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
}

/// Where it leads to enter something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Step {
    Done {
        plugin: Box<Plugin>,
    },
    /// It needs this as well, such as the code of a second factor.
    Asks {
        setting: String,
        why: String,
    },
}

/// A program that the AI wrote, for a new plugin or one that it wrote before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildPlugin {
    #[serde(default)]
    pub id: Option<Uuid>,
    pub code: String,
    /// What is new, in one sentence.
    pub why: String,
}

/// Everything about a plugin that helps to improve it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginProgram {
    pub plugin: Plugin,
    pub code: String,
    /// What it noted lately, the oldest first.
    pub log: Vec<String>,
    /// Its tables, and how many rows it has in each of them.
    pub tables: BTreeMap<String, u64>,
}

/// Something that a plugin offers to do, for the AI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionAbout {
    pub about: String,
    /// What it takes, in the notation of TypeScript.
    #[serde(default)]
    pub input: String,
    /// Whether it changes something.
    #[serde(default)]
    pub changes: bool,
    /// Whether somebody has to say yes every time.
    #[serde(default)]
    pub careful: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsePlugin {
    pub action: String,
    pub input: Map<String, Value>,
}
