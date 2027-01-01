//! Talking to the hub's AI: conversations, what it wants to know, and what it does on its own.
//!
//! An app loads what it shows with ordinary requests and keeps it current with one stream of [`AiEvent`]s.

pub mod browser;
pub mod computer;
pub mod computers;
pub mod handling;
pub mod page;
pub mod record;
pub mod team;

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use self::{
    computer::{FileChange, Picture, RunningCommand},
    record::Record,
};
use crate::{
    Audience, Chosen,
    access::Saved,
    activity::Sent,
    changes::ChangedThing,
    connectors::{Form, FormAnswers},
    known_look::from_elsewhere,
    notices::{Notice, Thing},
    screens::Look,
    wiki::{InstructionIn, Topic},
};

/// The topic of the models: somebody chose another one, or can choose from others.
pub const MODELS: &str = "models";

/// Whether the AI can be used, and what this person may choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiStatus {
    /// False until the owner has chosen a model.
    pub ready: bool,
    /// What there is to choose from. The first one is used by everybody who has not chosen.
    pub models: Vec<AiChoice>,
    /// The name of the one that this person uses.
    pub model: Option<String>,
    /// How hard it thinks for them.
    #[serde(default)]
    pub effort: AiEffort,
    /// Names of the models that step in when another one does not answer, in this order.
    #[serde(default)]
    pub standins: Vec<String>,
    /// Who runs the models that may read something for this person, such as `Anthropic`. Empty if all of them run at home.
    #[serde(default)]
    pub sends_to: Vec<String>,
}

/// A model that somebody can use, without what only administrators should know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiChoice {
    /// What people see, from [`AiModel::name`].
    pub name: String,
    /// The provider's name for it.
    pub model: String,
    /// Who runs it, such as `Claude` or `The computer in the basement`.
    pub provider: String,
    /// Nothing that is said to it leaves the home.
    pub at_home: bool,
    /// Somebody brought it for themselves. Only they can use it, and they pay for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// It is part of a subscription that they have with the provider, so there is no bill for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan: bool,
}

/// Chooses a model for everything the AI does for this person. The default one when empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseModel {
    pub model: Option<String>,
}

/// Chooses how hard the AI thinks about what this person says. The usual effort of each model when empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseEffort {
    pub effort: Option<AiEffort>,
}

/// Which model gave an answer, and what that took.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Made {
    #[serde(flatten)]
    pub by: AiChoice,
    pub dollars: f64,
    /// Tokens it read, including those it remembered.
    pub read: u64,
    pub remembered: u64,
    pub written: u64,
    pub milliseconds: u64,
    /// How many requests this is the sum of. Not known of what was written down before the hub counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<u32>,
    /// What the money went to. Empty if it was free.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub costs: Vec<Cost>,
    /// Set when it stepped in for the model that was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead: Option<Instead>,
    /// Set when this part was another kind of work than the rest of the conversation, which another model may do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<AiUse>,
}

/// A part of what an answer cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub of: CostOf,
    pub tokens: u64,
    pub dollars: f64,
}

/// What a model gets paid for. The first four are what it reads, as in the parts of a
/// [`ModelRequest`](crate::activity::ModelRequest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostOf {
    Instructions,
    Tools,
    Background,
    Conversation,
    Output,
    WebSearch,
}

/// For whom a model stepped in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instead {
    /// The name of the model that was chosen.
    pub of: String,
    pub why: Absence,
}

/// Why a model does not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Absence {
    Unreachable,
    /// The account with the provider is empty, or has reached a limit there.
    NoCredit,
    /// The same for a subscription, which can be used again after a while.
    PlanUsedUp,
    KeyRefused,
    /// Somebody has to sign in to the provider again to use their subscription.
    SignedOut,
    /// The monthly limit that the owner has set for the hub is used up.
    LimitReached,
    /// It could not do something with this conversation.
    Failed,
}

/// Something that is wrong with a model right now, for the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTrouble {
    /// Set when it goes for everything this provider has.
    pub provider: Option<String>,
    /// The name of the model that was asked.
    pub model: String,
    pub why: Absence,
    /// What the provider said.
    pub message: String,
    pub since: Timestamp,
}

/// The owner's choice of AI for the whole hub.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub providers: Vec<AiProvider>,
    /// The first one is the default.
    pub models: Vec<AiModel>,
    /// Name of the model for small jobs such as titles. The default model when empty.
    pub small_model: Option<String>,
    /// Names of the models that step in when another one does not answer, in the order of the ranking. What was meant for a
    /// model at home only goes to others at home.
    pub standins: Vec<String>,
    /// Names of the models, the best one first. It does what [`AiUse::Building`] is about. The hub always sends all of them, and
    /// keeps what it has when this is empty. Whoever sends what is in `suggested` gets every later suggestion as well.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ranking: Option<Vec<String>>,
    /// The ranking that the hub would choose. It only sends this.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggested: Vec<String>,
    /// Names of the models that the owner chose for some kinds of work. The hub chooses for the others.
    pub uses: BTreeMap<AiUse, String>,
    /// Who searches the web when no model can, or none of those that can answers.
    pub web_search: WebSearch,
    /// How many tokens the AI may use per person and day for work it does on its own. Conversations with a person are
    /// never cut off.
    pub daily_tokens: Option<u64>,
    /// How many dollars the AI may cost in a month, for everybody together. No limit when empty.
    pub monthly_dollars: Option<u32>,
    /// How many of these dollars the AI may cost for one person, by the id of the person. Those who aren't here have no limit
    /// of their own.
    pub people_dollars: BTreeMap<Uuid, u32>,
    /// Changed on its own, and not together with the rest.
    pub household: HouseholdAutonomy,
    /// Names of the models that ran at home and are gone. What was meant for one of them still stays at home. The hub keeps
    /// this list, and never gives one of these names to a model that runs somewhere else.
    pub were_at_home: BTreeSet<String>,
}

/// A search on the web that works with every model. Claude and OpenAI have one of their own, which comes first.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSearch {
    pub engine: SearchEngine,
    /// Only for one that runs at home, such as `http://192.168.1.20:8080`.
    pub address: Option<String>,
    /// Only ever sent to the hub, like the key of an [`AiProvider`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub has_key: bool,
}

impl std::fmt::Debug for WebSearch {
    /// Leaves out the key, so that it cannot end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSearch")
            .field("engine", &self.engine)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    /// Needs no account.
    #[default]
    Parallel,
    Brave,
    Searxng,
}

/// What the AI has cost since the beginning of the month.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSpending {
    /// Such as `2026-12`.
    pub month: String,
    pub dollars: f64,
    /// By the provider's name for the model.
    pub models: BTreeMap<String, f64>,
    /// By what it was for. Together a little less than all of it in the month in which this began to be counted.
    pub uses: BTreeMap<AiUse, f64>,
    /// For whom it was, by the id of the person. What was for several people is not in it.
    #[serde(default)]
    pub people: BTreeMap<Uuid, f64>,
}

/// What the AI costs because of one person.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MyAiSpending {
    /// What the home paid this month, in dollars.
    pub home: f64,
    /// What it pays at most.
    pub limit: Option<u32>,
    /// What this person paid themselves.
    pub own: AiSpending,
}

/// What people get from the AI. Each of these can have a model of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiUse {
    /// Somebody talks to it.
    Assistant,
    /// It works in a folder on somebody's computer.
    Coding,
    /// It writes what runs without it from then on, such as an automation, a page of the app or a plugin.
    Building,
    /// It listens to the chats that it is a member of, and answers there.
    Messages,
    /// Somebody told it to keep doing something.
    Tasks,
    /// It looks for something to do for them on its own.
    Suggestions,
    /// It keeps the wiki up to date.
    Wiki,
    /// It reads emails and documents, and gives things their names.
    Reading,
    /// It looks at photos, to name albums and to find the best ones.
    Photos,
    /// It finds a title for a chat, or decides something with a word.
    Small,
    /// Something that a later hub counts.
    #[serde(other)]
    Other,
}

impl AiUse {
    /// In the order in which people see them, without what this hub does not know.
    pub const ALL: [Self; 10] = [
        Self::Assistant,
        Self::Building,
        Self::Coding,
        Self::Messages,
        Self::Tasks,
        Self::Suggestions,
        Self::Reading,
        Self::Photos,
        Self::Wiki,
        Self::Small,
    ];

    /// Whether this is work in the background, which the model for small tasks does unless somebody chooses another one. For
    /// building it is the best model, and for everything else the default model.
    pub fn is_small(self) -> bool {
        !matches!(self, Self::Assistant | Self::Coding | Self::Building | Self::Messages | Self::Tasks)
    }
}

/// What the AI looks at in the background, once somebody has allowed it. People are asked once for each of these, when there
/// is something to look at. A model that runs at home needs no permission: nothing leaves the home, and it is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiSees {
    /// To name albums, and for whatever the hub cannot tell by itself.
    Photos,
    /// What somebody uploads without choosing a place, to find one for it. It is theirs alone until it has one.
    Uploads,
    /// Something that a later hub asks for.
    #[serde(other)]
    Other,
}

impl AiSees {
    pub const ALL: [Self; 2] = [Self::Photos, Self::Uploads];

    /// Which kind of work it is for. The model for that is the one that looks.
    pub fn is_for(self) -> AiUse {
        match self {
            Self::Photos => AiUse::Photos,
            Self::Uploads => AiUse::Tasks,
            Self::Other => AiUse::Other,
        }
    }
}

/// Whether the AI may look at something of a person, of a group or of everybody at home.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiMaySee {
    pub what: AiSees,
    pub space: Audience,
    /// Who looks at it, or would. None without an AI.
    pub model: Option<AiChoice>,
    pub allowed: bool,
    /// Nobody has decided yet, or they agreed to another provider, so an app asks. Only for whoever decides.
    #[serde(default)]
    pub asks: bool,
    /// Whether the person who asks the hub for this decides about it. Administrators do for everybody at home.
    #[serde(default)]
    pub yours: bool,
    /// How much it costs in a month at most, in dollars. None if there is no such limit. There is one for everything that
    /// the home pays for, so what everybody sees and what groups see have it together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<f64>,
}

/// Allows the AI to look at something, or takes that back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetAiSee {
    pub what: AiSees,
    pub space: Audience,
    pub allowed: bool,
}

/// Which model does what, and what the models cost.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AiUses {
    /// For the person who asks.
    pub own: Vec<AiUseNow>,
    /// For whoever has not chosen anything.
    pub home: Vec<AiUseNow>,
    /// About how many dollars a hundred messages cost, by the name of the model. Not there for models that are free.
    pub hundred: BTreeMap<String, f64>,
    /// What this person can choose from, the best one first. Those that they brought themselves come last.
    #[serde(default)]
    pub models: Vec<AiChoice>,
    /// How hard it thinks about what they say.
    #[serde(default)]
    pub effort: AiEffort,
    /// Who goes on for a model that ran at home and is gone, by its name. None if nothing else runs at home.
    #[serde(default)]
    pub instead: BTreeMap<String, Option<AiChoice>>,
    /// What models at home got wrong when the hub tried them out, such as “what is private”, by the name of the model.
    /// The hub asks people about that instead.
    #[serde(default)]
    pub too_small_for: BTreeMap<String, Vec<String>>,
}

/// Which models the AI of this home uses in a chat between people. Whoever lives here and is in the chat can choose. The
/// home pays, so they choose from what it has set up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiInChat {
    /// Who writes what it says there. [`ChosenBy::Person`] stands for the people in the chat.
    pub now: AiUseNow,
    /// Who would, if nobody had chosen one in the chat.
    pub usual: AiUseNow,
    /// Who reads every new message first, to find out whether there is something to say.
    pub listens: Option<AiChoice>,
    /// Who does what [`AiUse::Building`] is about there.
    #[serde(default)]
    pub builds: Option<AiChoice>,
    pub effort: AiEffort,
    /// What there is to choose from, the best one first.
    pub models: Vec<AiChoice>,
    /// As in [`AiUses::hundred`].
    pub hundred: BTreeMap<String, f64>,
    /// Who runs the models that may read something there. Empty if all of them run at home.
    pub sends_to: Vec<String>,
    /// The model that was chosen there, if the home does not have it any more.
    #[serde(default)]
    pub gone: Option<String>,
}

/// Which model does this kind of work for somebody, and who chose it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiUseNow {
    pub what: AiUse,
    /// None if there is no model.
    pub model: Option<AiChoice>,
    pub chosen_by: ChosenBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChosenBy {
    /// This person, for this kind of work.
    Person,
    /// This person, for everything.
    Default,
    /// The owner of the home.
    Home,
    /// Nobody for this alone. It is the first one in [`AiSettings::ranking`] that may do it.
    Ranking,
    #[serde(other)]
    Hub,
}

/// Chooses a model for one kind of work, for the person who asks. The home and the hub choose when it is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseForUse {
    pub what: AiUse,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProtocol {
    Claude,
    #[serde(rename = "openai")]
    OpenAi,
    /// What most programs for running models at home speak.
    #[serde(rename = "openai_chat")]
    OpenAiChat,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProvider {
    /// Chosen by the owner, such as `Claude` or `The computer in the basement`.
    pub name: String,
    pub protocol: AiProtocol,
    /// Such as `http://localhost:11434/v1`. The provider's own service when empty.
    #[serde(default)]
    pub address: Option<String>,
    /// Only ever sent to the hub. When reading the settings this is empty and `has_key` tells whether there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default)]
    pub has_key: bool,
    /// Somebody signed in there instead, so that their subscription pays. Only for what they bring for themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AiAccount>,
    /// It is at home, but passes what it gets on to a service outside, as LiteLLM can. The hub knows by itself which models
    /// Ollama runs in its cloud.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub passes_on: bool,
}

/// An account with a provider that has a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiAccount {
    pub id: Uuid,
    /// The id of the service where they signed in, such as `chatgpt`.
    pub service: String,
    /// Who they are there, such as their email address.
    pub username: String,
}

impl std::fmt::Debug for AiProvider {
    /// Leaves out the key, so that it cannot end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiProvider").field("name", &self.name).field("address", &self.address).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiEffort {
    Low,
    #[default]
    Medium,
    High,
    Highest,
}

/// What a provider charges, in dollars for a million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiPrice {
    pub input: f64,
    /// For what it remembers from the last request.
    pub cached: f64,
    pub output: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiModel {
    /// What people see. Unique.
    pub name: String,
    /// Name of the [`AiProvider`].
    pub provider: String,
    /// The provider's name for the model.
    pub model: String,
    /// How many tokens fit into one request.
    pub context_window: u32,
    /// The longest answer.
    pub max_output: u32,
    #[serde(default)]
    pub effort: AiEffort,
    /// Lets the provider search the web for the model.
    #[serde(default)]
    pub web_search: bool,
    /// Only needed for models whose price the hub does not know. Without it they count as expensive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<AiPrice>,
}

/// A model a provider offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiOffer {
    pub model: String,
    /// How the provider writes the name for people.
    #[serde(default)]
    pub title: Option<String>,
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
    #[serde(default)]
    pub price: Option<AiPrice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Chat,
    /// Work the AI does on its own, now and then.
    Task,
    /// Part of the work of another conversation.
    Helper,
    /// The AI puts in order what it learned.
    Tidying,
    /// The AI looks into something that it noticed by itself, see [`Idea`].
    Idea,
}

/// How much the AI does that nobody has asked for. The same four words stand everywhere where people decide that, and each
/// place says what they mean there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Autonomy {
    /// Nothing.
    OnlyWhenAsked,
    /// It looks for things to help with, and changes nothing before someone says yes.
    Suggests,
    /// It does what is obvious and can be undone, and says so. In what people keep track of, it adds, fills in and changes
    /// things, but deletes nothing. Their files, pages and rules stay as they are. It suggests everything else.
    #[default]
    HelpsOut,
    /// It also moves, renames and deletes what is there already, as often as there is something to do.
    WorksFreely,
}

impl Autonomy {
    pub const ALL: [Self; 4] = [Self::OnlyWhenAsked, Self::Suggests, Self::HelpsOut, Self::WorksFreely];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::OnlyWhenAsked => "Only when asked",
            Self::Suggests => "Suggests",
            Self::HelpsOut => "Helps out",
            Self::WorksFreely => "Works freely",
        }
    }

    /// Whether it changes something by itself.
    pub fn acts(self) -> bool {
        self >= Self::HelpsOut
    }
}

/// What the AI can change without being asked, once it does more than suggest. All of it can be undone, apart from what
/// it has said to someone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    /// Events, lists and everything else that people keep track of.
    Plans,
    Files,
    /// Where it is, and drafts. Without being asked it never sends one. Each mailbox can have a level of its own.
    Mail,
    /// Questions to people at home, when nobody else knows. What it has to tell them stands in its report.
    Messages,
    Devices,
}

impl Area {
    /// In somebody's own things, besides mail.
    pub const OF_A_PERSON: [Self; 2] = [Self::Plans, Self::Files];
    /// In what everyone at home shares.
    pub const OF_THE_HOUSEHOLD: [Self; 4] = [Self::Plans, Self::Files, Self::Messages, Self::Devices];

    /// What people call it, where they choose how much the AI does there.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plans => "Calendars and lists",
            Self::Files => "Files and albums",
            Self::Mail => "Email",
            Self::Messages => "Questions to people at home",
            Self::Devices => "Lights and devices",
        }
    }

    pub fn topic(self) -> Topic {
        Topic::all(match self {
            Self::Plans => "plans",
            Self::Files => "files",
            Self::Mail => "mail",
            Self::Messages => "messages",
            Self::Devices => "devices",
        })
    }
}

/// How much the AI does by itself, in everything and in some of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomySettings {
    /// Wherever people have not chosen another one.
    pub level: Autonomy,
    /// Where they want more or less of it, such as in their files or in one mailbox.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub areas: BTreeMap<Topic, Autonomy>,
}

impl AutonomySettings {
    /// What a person begins with. An email that somebody else has moved is easily missed, so how much it does with mail is a
    /// choice of its own.
    pub fn at_first() -> Self {
        Self { level: Autonomy::default(), areas: BTreeMap::from([(Area::Mail.topic(), Autonomy::Suggests)]) }
    }

    /// What counts there: the level of this one, of what it is a part of, or the one for everything.
    pub fn of(&self, topic: &Topic) -> Autonomy {
        let own = topic.with_all_above().into_iter().rev().find_map(|topic| self.areas.get(&topic).copied());
        own.unwrap_or(self.level)
    }

    /// The highest level that there is anywhere.
    pub fn highest(&self) -> Autonomy {
        self.areas.values().copied().fold(self.level, Autonomy::max)
    }

    /// With none, it is as in everything from now on.
    pub fn choose(&mut self, topic: Topic, level: Option<Autonomy>) {
        match level {
            Some(level) => _ = self.areas.insert(topic, level),
            None => _ = self.areas.remove(&topic),
        }
    }

    /// As far as somebody allows it who may allow less.
    pub fn at_most(mut self, most: Autonomy) -> Self {
        self.level = self.level.min(most);
        self.areas.values_mut().for_each(|level| *level = (*level).min(most));
        self
    }
}

/// How much the AI does by itself in one place, such as a mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseLevel {
    pub topic: Topic,
    /// None if it is as in everything.
    pub level: Option<Autonomy>,
}

/// What the owner decides for everyone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HouseholdAutonomy {
    /// For what everyone at home shares.
    pub shared: AutonomySettings,
    /// Nobody can choose more than this for their own things.
    pub most: Autonomy,
    /// Whether somebody has chosen any of it. The hub keeps this, so that whoever chose to get suggestions goes on getting them.
    #[serde(default)]
    pub is_chosen: bool,
}

impl Default for HouseholdAutonomy {
    /// A row in a table is as it was after an undo. A room that got cold is not, so devices are a choice of their own.
    fn default() -> Self {
        let areas = BTreeMap::from([(Area::Devices.topic(), Autonomy::Suggests)]);
        let shared = AutonomySettings { level: Autonomy::default(), areas };
        Self { shared, most: Autonomy::WorksFreely, is_chosen: false }
    }
}

/// What the AI noticed by itself, for this person and for the household, and what came of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ideas {
    /// For what only this person has.
    pub autonomy: AutonomySettings,
    pub household: HouseholdAutonomy,
    /// Whether it looks for something right now.
    pub is_looking: bool,
    /// Whether they wanted most of what it suggested, so that it could do such things without asking.
    #[serde(default)]
    pub has_earned_more: bool,
    #[serde(default)]
    pub household_has_earned_more: bool,
    /// The newest first.
    pub ideas: Vec<Idea>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Idea {
    pub id: Uuid,
    /// Where it looked into it.
    pub conversation: Uuid,
    /// Whether it is about what everyone at home shares, so that everyone sees it.
    #[serde(default)]
    pub is_shared: bool,
    /// What it noticed.
    pub lead: String,
    /// None while it still looks into it, and when it was not worth anyone's time.
    pub suggestion: Option<Suggestion>,
    /// What it did without being asked.
    #[serde(default)]
    pub report: Option<Report>,
    /// What came of it in the hub, and who could see it then. Also what came of a suggestion that somebody wanted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<Saved>,
    /// None as long as it is open.
    pub outcome: Option<IdeaOutcome>,
    /// What somebody wrote that it follows from, such as a note on the wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<Thing>,
    pub at: Timestamp,
}

/// What the AI says about something that it did without being asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub title: String,
    pub text: String,
    /// Every change it made, as steps such as `Creating an event`. The hub writes them down, and not the AI.
    #[serde(default)]
    pub did: Vec<String>,
    /// Whether there is something to undo.
    pub can_undo: bool,
}

/// What came of undoing something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undone {
    /// How many changes had to stay, because someone has changed the same things since.
    pub stayed: usize,
    /// How many had to stay because they are in a group that the person is no longer in.
    #[serde(default)]
    pub out_of_reach: usize,
}

impl Undone {
    pub fn in_words(&self) -> String {
        let changes = |count: usize| if count == 1 { "1 change".into() } else { format!("{count} changes") };
        let stayed = (self.stayed > 0).then(|| format!("{} that someone has edited since", changes(self.stayed)));
        let out_of_reach = (self.out_of_reach > 0)
            .then(|| format!("{} in a group that you're no longer in", changes(self.out_of_reach)));
        match (stayed, out_of_reach) {
            (None, None) => "Undone".into(),
            (Some(one), None) | (None, Some(one)) => format!("Undone, except for {one}"),
            (Some(one), Some(other)) => format!("Undone, except for {one} and {other}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub title: String,
    pub text: String,
    /// What it does when somebody says yes, such as `Order them`.
    pub button: String,
    /// The question to answer with that text, or with [`NOT_NOW`]. None once it is answered.
    pub call: Option<Uuid>,
}

/// The answer to a [`Suggestion`] that nobody wants.
pub const NOT_NOW: &str = "Not now";

/// The [problem](Conversation::problem) of a conversation that goes on once the owner allows more money for the month.
pub const LIMIT_REACHED: &str = "Monthly AI limit reached";

/// How the result of a step begins for the AI if somebody did not allow it. The apps know it by that.
pub const SAID_NO: &str = "The person said no";

/// The result of a step for the AI if somebody stopped it.
pub const STOPPED: &str = "Stopped by the person.";

const SIGNED_OUT: (&str, &str) = ("You need to sign in to ", " again");

/// The [problem](Conversation::problem) of a conversation whose plan the hub can't use until somebody signs in again.
pub fn signed_out_of(provider: &str) -> String {
    let (before, after) = SIGNED_OUT;
    format!("{before}{provider}{after}")
}

/// The name of the provider if that is the problem.
pub fn is_signed_out_of(problem: &str) -> Option<&str> {
    let (before, after) = SIGNED_OUT;
    problem.strip_prefix(before)?.strip_suffix(after)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeaOutcome {
    /// It was not worth a suggestion.
    Nothing,
    Wanted,
    NotWanted,
    NoAnswer,
    /// It did it without being asked.
    Done,
    Undone,
}

/// What came of asking the AI to look around now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookedAround {
    /// Whether it found something that it looks into.
    pub found: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationState {
    Idle,
    Working,
    /// Cannot go on before somebody answers a [`Call`].
    Waiting,
    /// Stopped by a problem. The conversation can be continued.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: Uuid,
    pub title: String,
    pub kind: ConversationKind,
    /// The conversation a helper works for, or the one of the task that this is one time of.
    pub parent: Option<Uuid>,
    /// The [task](Schedule) that is set up here, or that does its work here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Uuid>,
    /// The calls there that gave the helper something to do, the first one first. They refer to [`AiPart::Call::id`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    pub state: ConversationState,
    /// Why it failed, or why it is taking so long.
    pub problem: Option<String>,
    /// What somebody has to answer or allow before it goes on, such as `Should I invite Rose as well?`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<String>,
    /// Set when it does not use the default model.
    pub model: Option<String>,
    /// Set when it does not think as hard as its model usually does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<AiEffort>,
    /// The [project](crate::projects::Project) it belongs to.
    #[serde(default)]
    pub project: Option<Uuid>,
    /// Where the AI works: in the folder of its project, if that has one for this person, or in one of its own.
    pub computer: Option<Computer>,
    /// The other computers that it uses as well, one folder on each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_on: Vec<Computer>,
    pub archived: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Conversation {
    /// Everywhere that the AI works, the main place first.
    pub fn places(&self) -> impl Iterator<Item = &Computer> {
        self.computer.iter().chain(&self.also_on)
    }

    pub fn place_on(&self, device: Uuid) -> Option<&Computer> {
        self.places().find(|place| place.device_id == device)
    }
}

/// A folder on somebody's own computer that the AI may work in. The app or the helper there does the work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub device_id: Uuid,
    /// Such as `Emil-stationary`.
    pub name: String,
    pub folder: String,
    /// Such as `windows`.
    pub platform: String,
    #[serde(default)]
    pub freedom: Freedom,
    /// Nobody has chosen this folder. It was made for the files of one conversation, see
    /// [`Ask::OwnFolder`](computers::Ask::OwnFolder).
    #[serde(default)]
    pub is_own: bool,
}

impl Computer {
    /// However freely the AI may work there.
    pub fn is_same_place(&self, other: &Self) -> bool {
        self.device_id == other.device_id && self.folder == other.folder
    }

    /// Takes the place of the one on the same computer. Without a folder it only makes that one go away.
    pub fn put_among(self, places: &mut Vec<Self>) {
        match places.iter().position(|place| place.device_id == self.device_id) {
            Some(at) if self.folder.is_empty() => drop(places.remove(at)),
            Some(at) => places[at] = self,
            None if self.folder.is_empty() => {}
            None => places.push(self),
        }
    }
}

impl Conversation {
    /// What kind of work this is, unless it is the one in which the AI follows a chat between people.
    pub fn work(&self) -> AiUse {
        match self.kind {
            // In a folder of its own it makes whatever somebody asks for.
            _ if self.computer.as_ref().is_some_and(|computer| !computer.is_own) => AiUse::Coding,
            ConversationKind::Chat | ConversationKind::Helper => AiUse::Assistant,
            ConversationKind::Task => AiUse::Tasks,
            ConversationKind::Tidying => AiUse::Wiki,
            // Nobody has asked for it. Once somebody wants what was suggested, it is a task.
            ConversationKind::Idea => AiUse::Suggestions,
        }
    }
}

/// The computer that a step runs on. It may be gone by now, or have another name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunsOn {
    pub device_id: Uuid,
    /// The one that it had then.
    pub name: String,
    #[serde(default)]
    pub in_sandbox: bool,
}

/// What the AI may do in a folder without a question. It is written down on that computer, which only lets the person's
/// other devices change it if they may [use it](computers::AboutComputer::is_shared).
///
/// Whatever it is, commands that only look never need a question, and those that need more than the folder or cannot be
/// undone always do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freedom {
    /// Look at everything and make a plan, but change nothing.
    Look,
    /// Ask before every change and every command.
    #[default]
    Ask,
    /// Change files, and run commands in a sandbox. Ask before commands that don't run in one.
    Files,
    /// Change files and run commands, without a sandbox.
    Everything,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewConversation {
    pub title: Option<String>,
    pub model: Option<String>,
    pub project: Option<Uuid>,
}

/// Someone begins to write, in this conversation or in a new one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AboutToWrite {
    pub conversation: Option<Uuid>,
    /// Where a new one belongs.
    pub project: Option<Uuid>,
}

/// Fields that are missing stay as they are.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// An empty name goes back to the default model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How hard it thinks from now on. The usual effort of its model with `Some(None)`.
    #[serde(default, deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
    pub effort: Option<Option<AiEffort>>,
    /// Nil takes it out of its project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Uuid>,
    /// Where it works, and how freely. In a project with a folder, the project decides that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer: Option<Computer>,
    /// Another computer that it uses as well, and how freely. An empty folder ends that. In a project with a folder, it
    /// counts for the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub also_on: Option<Computer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

impl ConversationChange {
    /// What an app shows until the hub says it too.
    pub fn apply_to(&self, known: &mut Conversation) {
        if let Some(title) = &self.title {
            known.title.clone_from(title);
        }
        if let Some(archived) = self.archived {
            known.archived = archived;
        }
        if let Some(project) = self.project {
            known.project = Some(project).filter(|project| !project.is_nil());
        }
    }
}

/// A helper of a conversation, and how far it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Helper {
    pub conversation: Conversation,
    /// Who thinks there. Nobody if there is no model any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<AiChoice>,
    pub effort: AiEffort,
    /// What it is doing right now, such as `Reading Contract.pdf`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// How often it has asked its model until now.
    pub steps: u32,
    pub dollars: f64,
    /// How long it has worked until now.
    pub milliseconds: u64,
    /// Someone stopped it before it was done.
    #[serde(default)]
    pub was_stopped: bool,
}

impl Helper {
    /// Whether it is at work, or waits for a person.
    pub fn is_busy(&self) -> bool {
        matches!(self.conversation.state, ConversationState::Working | ConversationState::Waiting)
    }
}

/// A conversation with everything there is to show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationDetails {
    pub conversation: Conversation,
    /// Oldest first.
    pub entries: Vec<Entry>,
    /// Tool calls that are not finished yet.
    pub calls: Vec<Call>,
    /// What came out of those that are done, while others that the AI made together with them are not. Each is an
    /// [`EntryBody::Result`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<EntryBody>,
    /// Messages the AI has not seen yet.
    pub queued: Vec<Queued>,
    /// What the AI is writing right now.
    pub draft: Option<Draft>,
    /// Commands on the person's computer that run right now.
    #[serde(default)]
    pub commands: Vec<RunningCommand>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub thinking: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub id: Uuid,
    pub content: Vec<Content>,
}

/// A new conversation, and its first message on its way to the AI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Begun {
    pub conversation: Conversation,
    pub queued: Queued,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
    },
    /// Base64 data of a PNG, JPEG, GIF or WebP.
    Image {
        media_type: String,
        data: String,
    },
    /// Anything else, such as a PDF or an email. It is among the files of the hub, and only the reference is in here.
    File {
        id: Uuid,
        name: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewMessage {
    pub content: Vec<Content>,
    /// Waits until the AI is done instead of interrupting it.
    #[serde(default)]
    pub later: bool,
    /// Replaces this earlier message of the person and everything after it. Without any content, the earlier message stays as
    /// it is and gets another answer.
    #[serde(default)]
    pub replaces: Option<Uuid>,
    /// Also undoes what the AI has changed since that earlier message, as far as that is possible.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo: bool,
    /// Where the person is, such as `Europe/Oslo`. The AI needs it for times.
    #[serde(default)]
    pub time_zone: Option<String>,
    /// The AI wrote these words, and the person pressed something of it that sends them. This is what stood there, or
    /// nothing if nobody can tell what they saw, such as in a design. So the words prove nothing about what they want.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressed: Option<String>,
}

/// A conversation that begins with a message, so that there is never one with nothing in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FirstWords {
    #[serde(default)]
    pub conversation: NewConversation,
    pub message: NewMessage,
}

/// One step of a conversation. Entries never change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Uuid,
    pub created_at: Timestamp,
    #[serde(flatten)]
    pub body: EntryBody,
}

/// What the work of a helper changed outside of its conversation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// What left the home.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<Sent>,
    /// The [`Change`](crate::changes::Change) that it may have made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deed: Option<Uuid>,
    /// What it saved, changed or deleted in the hub, and who could see that right afterwards.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<Saved>,
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        self.sent.is_empty() && self.deed.is_none() && self.saved.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryBody {
    Person {
        content: Vec<Content>,
    },
    /// Something the hub told the AI, such as that it is time for a scheduled task.
    Notice {
        text: String,
        /// What a helper found out, which is long and first of all for the AI.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report: Option<String>,
        /// What that helper did.
        #[serde(default, skip_serializing_if = "Effects::is_empty")]
        effects: Effects,
    },
    Ai {
        parts: Vec<AiPart>,
        /// Somebody interrupted it here.
        #[serde(default)]
        interrupted: bool,
        /// Not known for what other programs have written.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<Made>,
    },
    /// What came out of a tool call of an earlier entry.
    Result {
        call: String,
        output: String,
        failed: bool,
        /// What the AI looked at in it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<Picture>,
        /// What it did to files on the person's computer.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changes: Vec<FileChange>,
        /// Where those files are. The conversation may work somewhere else by now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        changed_on: Option<Computer>,
        /// Nothing if it ran on the hub.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ran_on: Option<RunsOn>,
        /// The letter it read, which is shown with what the hub would add because of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paper: Option<Uuid>,
        /// What it did on the way.
        #[serde(default, skip_serializing_if = "Record::is_empty")]
        record: Record,
        /// What left the home with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sent: Vec<Sent>,
        /// The [`Change`](crate::changes::Change) that it may have made, together with other steps.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deed: Option<Uuid>,
        /// What it saved, changed or deleted in the hub, and who could see that right afterwards.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        saved: Vec<Saved>,
    },
    /// The AI summarised everything before this to have room for more. Earlier entries are still there for people.
    Summary {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiPart {
    /// A summary of what it thought.
    Thinking { text: String },
    /// Markdown.
    Text { text: String },
    /// Something the provider of the model did, such as a web search.
    Provider { title: String },
    Call {
        /// Refers to [`EntryBody::Result::call`] and [`Call::call`].
        id: String,
        name: String,
        /// What it does in a few words, for people.
        title: String,
        input: Value,
    },
}

/// What the AI says in a chat between people, finished or while it is still working on it. Everybody in the chat gets
/// it as it is, also in other homes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatAnswer {
    pub parts: Vec<AnswerPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Made>,
    /// By which members who live where the AI does can ask what the model got to read for the last of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnswerPart {
    /// Markdown.
    Text { text: String },
    /// What it thought about, in a few words.
    Thought { title: String },
    /// Something it did on the way. Members who live where the AI does can look into it, see [`ChatStep`].
    /// `name` is the tool.
    Step { call: String, name: String, title: String, state: StepState },
    /// Something to look at and use. `look` is what it showed when the AI made it, for whoever cannot reach the hub that
    /// it belongs to. `is_live` when it takes something from a database, so that it can change by itself.
    Piece {
        call: String,
        title: String,
        #[serde(deserialize_with = "from_elsewhere")]
        look: Look,
        is_live: bool,
    },
    /// From a newer hub. If there is something to see, it says in a field `text` what that is.
    #[serde(untagged)]
    Unknown(Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Working,
    Done,
    Failed,
}

impl ChatAnswer {
    /// All of it in words, for notifications and for finding it again.
    pub fn text(&self) -> String {
        let parts = self.parts.iter().filter_map(|part| match part {
            AnswerPart::Text { text } => Some(text.trim()),
            AnswerPart::Piece { title, .. } => Some(title.as_str()),
            AnswerPart::Unknown(all) => all["text"].as_str().map(str::trim),
            AnswerPart::Thought { .. } | AnswerPart::Step { .. } => None,
        });
        parts.filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n")
    }
}

impl From<String> for ChatAnswer {
    fn from(text: String) -> Self {
        Self { parts: vec![AnswerPart::Text { text }], ..Self::default() }
    }
}

/// What went into a step of a [`ChatAnswer`] and what came out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatStep {
    pub name: String,
    pub title: String,
    pub input: Value,
    /// Nothing while it is still going on.
    pub output: Option<String>,
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Record::is_empty")]
    pub record: Record,
    /// What left the home with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<Sent>,
    /// The [`Change`](crate::changes::Change) that it may have made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deed: Option<Uuid>,
    /// What it saved, changed or deleted in the hub. There, private means for those who are in the chat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<Saved>,
}

/// A tool call that is not finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub id: Uuid,
    pub conversation: Uuid,
    /// Refers to [`AiPart::Call::id`].
    pub call: String,
    pub name: String,
    pub title: String,
    pub waits_for: Option<WaitsFor>,
    /// Nothing if it runs on the hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_on: Option<RunsOn>,
    /// Since when it runs. None while it waits for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub began_at: Option<Timestamp>,
    /// What it has done so far.
    #[serde(default, skip_serializing_if = "Record::is_empty")]
    pub record: Record,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WaitsFor {
    /// The AI wants to do something that somebody has to allow.
    Approval {
        question: String,
        /// What would happen, in words that everybody understands, or the command that it would run.
        details: String,
        /// What would be different in the databases, and who could see it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview: Option<Box<Preview>>,
        /// Exactly what would run, for those who want to know.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        code: String,
        /// Whether [`Answer::AllowAlways`] is possible.
        can_always: bool,
        /// What that would allow, when it is not obvious.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        always: Option<String>,
        /// Whether [`Answer::AllowInConversation`] means more than this one time.
        #[serde(default = "yes")]
        can_repeat: bool,
        /// How it looks, if it is something to look at, such as a screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<Box<Look>>,
        /// The names of those who decide about it instead of a child whom the AI works for. The hub has asked them, so
        /// the child has nothing to answer and can only cancel it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        decided_by: Vec<String>,
    },
    /// The AI has a question. Any text is an answer, the choices are only suggestions.
    Question {
        question: String,
        /// What somebody has to know to answer it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        details: String,
        choices: Vec<String>,
    },
    /// The AI wants to keep something and can't tell who should see it. [`Answer::SeenBy`] says who.
    WhoSees {
        /// Such as `Who can see Leo's personal number?`.
        question: String,
        /// Why the AI is not sure, in a sentence.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        details: String,
        /// Who it could be. The AI would choose the first.
        choices: Vec<Viewers>,
    },
    /// The AI shows a change before it makes it. [`Answer::AllowOnce`] applies it, and [`Answer::Deny`] discards it.
    Preview {
        /// What it does, such as `Move the dentist to Thursday`.
        summary: String,
        /// What it would do when the AI showed it. Things may have happened since, so apps ask for it again.
        preview: Preview,
        /// Exactly what would happen, for those who want to know.
        details: String,
        /// Whom it reaches, in a sentence, if somebody has to know that before they apply it. Then the details are important.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reaches: Option<String>,
    },
    /// The AI needs a folder of the person, who chooses it on any of their computers. [`Answer::Folder`] says which.
    Folder {
        /// What it is for, in a sentence.
        question: String,
        /// The name of the computer that the AI has in mind.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        computer: Option<String>,
    },
    /// The person goes on with a web page themselves, because it needs something that only they may enter, such as a password
    /// or the number of a card. The AI sees nothing of it. [`Answer::AllowOnce`] gives the page back.
    TakeOver {
        /// What there is to do, such as `Enter the code from your phone`.
        what: String,
        /// The website, such as `example.com`. The page that is open there belongs to this conversation.
        site: String,
    },
    /// A connector wants to know something before it goes on. [`Answer::Filled`] tells it, and with [`Answer::Deny`] it has to
    /// do without.
    Form { form: Form },
    /// A connector does not let the hub in any more, so the person signs in there. It goes on by itself then, or with
    /// [`Answer::AllowOnce`].
    Connect {
        connector: Uuid,
        /// What the person calls it, such as `GitHub`.
        name: String,
        /// Why, if it is more than that they are signed out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// The AI has something to do on a website where the person has to sign in first. They do it on the page that
    /// [`BeginSignIn`] opens, and as soon as they are in, the hub answers this for everybody who waits for that website.
    SignIn(Box<SignIn>),
    /// That computer has to do it.
    Computer {
        device_id: Uuid,
        /// See [`ComputerCall::in_sandbox`](computers::ComputerCall::in_sandbox).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        in_sandbox: bool,
    },
}

/// Why somebody is asked to sign in, and what they have to do for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    /// The website, such as `example.com`. Empty if the person has to say which one it is.
    pub site: String,
    /// What to open, see [`BeginSignIn`].
    pub address: String,
    /// What the AI is going to do there, in a sentence.
    pub why: String,
    /// What it is about, if something from outside is the reason, such as the subject of an email and who has sent it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// They have never signed in there for the AI, so they have to look closely at whose website it is.
    pub is_new: bool,
    /// Other websites where they prove who they are, such as `bankid.no`.
    #[serde(default)]
    pub through: Vec<String>,
    #[serde(default)]
    pub their_part: TheirPart,
    /// Who outside of the home gets to read the pages there, such as `Claude`. None if they stay at home.
    #[serde(default)]
    pub reader: Option<String>,
}

impl SignIn {
    pub fn question(&self) -> String {
        if self.site.is_empty() { "Sign in to a website?".into() } else { format!("Sign in to {}?", self.site) }
    }

    /// The whole name of the place that opens, such as `login.example.com`.
    pub fn host(&self) -> &str {
        let rest = self.address.split_once("://").map_or(&*self.address, |(_, rest)| rest);
        rest.split(['/', '?', '#']).next().unwrap_or_default()
    }
}

/// What somebody has to do themselves when they sign in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TheirPart {
    /// Nobody knows yet how they sign in there.
    #[default]
    All,
    /// The hub does the steps from the last time. They do what only they can, such as entering a password.
    Secrets,
    /// The hub does all of it, except for their passkey.
    Passkey,
    /// The hub does all of it, except for what they approve somewhere else, such as on their phone.
    Approval,
}

impl WaitsFor {
    /// Those who have to answer instead of the child whom the AI works for.
    pub fn decided_by(&self) -> &[String] {
        match self {
            Self::Approval { decided_by, .. } => decided_by,
            _ => &[],
        }
    }

    /// What somebody has to do, in a line for people. `None` if nobody has to do anything.
    pub fn asks(&self) -> Option<Cow<'_, str>> {
        Some(match self {
            Self::Approval { question, .. }
            | Self::Question { question, .. }
            | Self::WhoSees { question, .. }
            | Self::Folder { question, .. } => question.into(),
            Self::Preview { summary, .. } => summary.into(),
            Self::TakeOver { what, .. } => what.into(),
            Self::Form { form } => match form.questions.first() {
                Some(question) => format!("{}: {}", form.connector, question.message).into(),
                None => format!("{} needs an answer", form.connector).into(),
            },
            Self::Connect { name, .. } => format!("Sign in to {name}?").into(),
            Self::SignIn(sign_in) => (&*sign_in.why).into(),
            Self::Computer { .. } => return None,
        })
    }
}

/// People at home who may see something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Viewers {
    Audience(Audience),
    /// Whoever is asked and these. Nothing is shared with only them yet, so there is no circle for them.
    Chosen(Chosen),
}

/// A website that the person has signed in to for the AI. It belongs to them alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Website {
    pub id: Uuid,
    /// As people read it, such as `example.com`.
    pub site: String,
    /// Where they signed in.
    pub address: String,
    /// None until they are done.
    pub signed_in_at: Option<Timestamp>,
    /// When the AI used it last.
    pub used_at: Option<Timestamp>,
    /// Whether the hub remembers the steps of the sign-in, to do them the next time. Never a password or a code.
    #[serde(default)]
    pub knows_way: bool,
    /// What the AI does there without asking each time.
    #[serde(default)]
    pub may: Vec<WebsiteRight>,
    /// The name of the AI that reads the pages there, from [`AiChoice::name`]. None for the one that they always use.
    #[serde(default)]
    pub reader: Option<String>,
}

/// Something that the AI may do on a website as the person without asking each time. It always asks before it pays, agrees to
/// something or changes an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebsiteRight {
    /// Goes there because something came in, such as an email. For what they ask themselves, it needs no permission.
    Visit,
    /// Books, moves and cancels appointments and the like.
    Book,
    /// Sends messages and forms.
    Send,
}

/// Changes what the AI does on a website. What is left out stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChangeWebsite {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub may: Option<Vec<WebsiteRight>>,
    /// Empty for the AI that they always use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reader: Option<String>,
    /// Forgets the steps of the sign-in. They stay signed in.
    #[serde(default)]
    pub forget_way: bool,
}

/// Opens a page on which the person signs in. It can be seen and used under the id of the [`Website`], in the place of a
/// conversation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BeginSignIn {
    /// People can leave out `https://`.
    pub address: String,
    /// The call that waits for it, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<Uuid>,
    /// They want to look at the website or do it all themselves, so the hub does no steps for them.
    #[serde(default)]
    pub by_hand: bool,
    /// The device in front of them can ask for their passkeys, see [`browser::BrowserNews::Passkey`].
    #[serde(default)]
    pub has_passkeys: bool,
}

/// What a change would do that nobody has made yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    /// What would be different. What matters most comes first.
    pub things: Vec<ChangedThing>,
    /// How many there are besides those.
    pub more: usize,
    /// Who can see them, and those that would be there then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<Audience>,
    /// What the person would have to know of then, such as that nobody is free to fetch a child.
    pub new: Vec<Notice>,
    /// What would no longer be the matter.
    pub settled: Vec<Notice>,
    /// Some part of the hub could not say what it would lead to.
    pub is_incomplete: bool,
    /// Somebody has changed the same things since, so it cannot be applied any more.
    pub is_outdated: bool,
}

impl Preview {
    /// Whether any of it comes from something that only this person can see.
    pub fn is_private(&self) -> bool {
        self.new.iter().chain(&self.settled).any(|notice| notice.private)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Answer {
    AllowOnce,
    AllowInConversation,
    AllowAlways,
    /// The text can say why.
    Deny {
        #[serde(default)]
        text: String,
    },
    Text {
        text: String,
    },
    /// From now on the conversation works there.
    Folder {
        computer: Computer,
    },
    /// These people can see it, and nobody else.
    SeenBy {
        viewers: Viewers,
    },
    /// What somebody filled in for a connector.
    Filled {
        answers: FormAnswers,
    },
}

/// What the hub says when somebody's tasks change, see [`Schedule`].
pub const SCHEDULES: &str = "schedules";

/// Something that happens by itself, later or again and again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: Uuid,
    pub title: String,
    /// What the AI will do.
    pub instructions: String,
    pub when: When,
    pub time_zone: String,
    /// When set, the hub looks at this by itself and only wakes the AI when it changed.
    pub watches: Option<Watch>,
    /// Where the AI does it.
    pub conversation: Uuid,
    pub enabled: bool,
    pub next_at: Option<Timestamp>,
    pub last_at: Option<Timestamp>,
    pub problem: Option<String>,
    /// The name of the model that does it, when that is not the one that does everything else.
    #[serde(default)]
    pub model: Option<String>,
    /// What it has cost in the last 30 days. None when that is part of a conversation about other things.
    #[serde(default)]
    pub dollars: Option<f64>,
    /// What the person wrote, exactly as they wrote it. Empty if they asked for it in a chat.
    #[serde(default)]
    pub words: String,
    /// The kinds of things that it is about, such as `mail`.
    #[serde(default)]
    pub about: Vec<String>,
    /// False while the AI works out when it has to do what.
    #[serde(default = "yes")]
    pub is_ready: bool,
    /// Whether everything that it sends to someone waits for a yes, also where that is allowed for good.
    #[serde(default)]
    pub asks_first: bool,
    /// The latest times that it did something, or wants to know something, the newest first.
    #[serde(default)]
    pub runs: Vec<TaskRun>,
    /// The line among the person's instructions that it does. Deleting one of them deletes the other as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction: Option<InstructionIn>,
}

/// One time that a task did its work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRun {
    pub conversation: Uuid,
    pub at: Timestamp,
    pub state: ConversationState,
    /// What came of it, in a sentence. Empty while it works.
    pub summary: String,
    /// Every change it made, in words.
    pub did: Vec<String>,
    /// What came of them in the hub, and who could see it then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<Saved>,
    pub can_undo: bool,
    pub undone: bool,
    /// What it asks, while it waits for an answer.
    pub question: Option<String>,
    /// Set if yes or no is an answer to that, so that apps can offer both right where they show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
}

/// Something that the AI only does if somebody says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// What [`Answer::AllowOnce`] and [`Answer::Deny`] are for.
    pub call: Uuid,
    /// What would happen, in words.
    pub details: String,
}

/// A task in somebody's own words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTask {
    pub words: String,
    /// What it is about, if it was written where only that is.
    #[serde(default)]
    pub about: Vec<String>,
    /// Where the person is, such as `Europe/Oslo`.
    #[serde(default)]
    pub time_zone: Option<String>,
}

impl Schedule {
    /// How many times it waits for an answer.
    pub fn questions(&self) -> usize {
        self.runs.iter().filter(|run| run.question.is_some()).count()
    }

    /// Whether it was only for once and that has been.
    pub fn is_over(&self) -> bool {
        !self.enabled && self.last_at.is_some() && matches!(self.when, When::Once(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    Once(Timestamp),
    EveryMinutes(u32),
    /// Minute, hour, day, month and weekday, as in `0 8 * * MON-FRI`.
    Cron(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Watch {
    WebPage(String),
    /// A query on the family's data.
    Home(String),
    /// A query on the person's private data.
    Private(String),
    /// A query on the data of a group at home.
    Group(GroupWatch),
    /// Somebody who shares where they are.
    Person(PersonWatch),
    /// Anything that the hub hears of, in words, such as "the school writes about the trip".
    Happens(String),
    /// Everything new of these kinds, such as `mail`.
    New(Vec<String>),
    /// Somebody was asked something.
    Answer(AnswerWatch),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupWatch {
    pub group: Uuid,
    pub query: String,
}

/// A question that the AI waits for an answer to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerWatch {
    /// Who was asked: a person, or a chat.
    pub from: String,
    pub question: String,
    /// The chat it was asked in. Otherwise the person was asked in their own conversation with the AI.
    pub chat: Option<Uuid>,
}

/// Somebody comes near a place, or leaves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersonWatch {
    pub person: Uuid,
    pub name: String,
    /// What people call the place.
    pub place: String,
    pub latitude: f64,
    pub longitude: f64,
    pub metres: f64,
    pub when: Passing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Passing {
    Comes,
    Leaves,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// What the person wants from now on, in their own words. The AI works out the rest again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asks_first: Option<bool>,
    /// The name of a model for this task. Empty for the one that does all tasks without their own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: Uuid,
    pub title: String,
    pub text: String,
    /// Worth interrupting somebody for.
    pub urgent: bool,
    pub conversation: Option<Uuid>,
    /// It only says that there is something in the conversation, such as an answer. Whoever sees that needs nothing else.
    #[serde(default)]
    pub repeats: bool,
    /// What came in that it is about, such as an email. Whoever wants to know more opens that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<handling::CameFrom>,
    pub created_at: Timestamp,
    pub read: bool,
}

/// What somebody has in front of them on a device, so that they get no notification about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InView {
    pub conversation: Option<Uuid>,
    /// Those that are open next to it, such as the one of a helper.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Uuid>,
}

/// Something the person allowed for good.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permission {
    pub key: String,
    /// What it allows, in words for people.
    pub about: String,
    pub created_at: Timestamp,
}

/// What changed. A new stream starts with [`AiEvent::Reload`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AiEvent {
    /// Events may have been missed, so load everything again.
    Reload,
    Conversation {
        conversation: Conversation,
    },
    ConversationDeleted {
        conversation: Uuid,
    },
    /// A message waits for the AI, or no longer does.
    Queued {
        conversation: Uuid,
        queued: Vec<Queued>,
    },
    Entry {
        conversation: Uuid,
        entry: Entry,
    },
    /// This entry and everything after it are no longer a part of the conversation. What replaces them comes next.
    Replaced {
        conversation: Uuid,
        entry: Uuid,
    },
    /// More of what the AI is thinking and writing. The finished entry replaces it. `at` is how many bytes of the
    /// [`Draft`] come before it, so that an app that has just loaded the draft neither repeats nor misses anything.
    Thinking {
        conversation: Uuid,
        at: usize,
        text: String,
    },
    Text {
        conversation: Uuid,
        at: usize,
        text: String,
    },
    /// What the AI was writing is gone, because it starts over or was interrupted.
    DraftDropped {
        conversation: Uuid,
    },
    /// A call has started, begins to wait for somebody, or has done something more, see [`Call::record`].
    Call {
        call: Call,
    },
    CallDone {
        conversation: Uuid,
        call: String,
        /// The [`EntryBody::Result`]. The entry itself only comes when all calls that the AI made together are done.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<EntryBody>,
    },
    /// How a command on the person's computer is getting on. Sent again and again while it prints, and once at its end.
    Command {
        command: RunningCommand,
    },
    Notification {
        notification: Notification,
    },
    /// Somebody has seen these, maybe in another app.
    NotificationsRead {
        ids: Vec<Uuid>,
    },
    /// This person uses another model from now on.
    ModelChosen {
        model: Option<String>,
    },
    /// The AI thinks harder or less hard for this person from now on.
    EffortChosen,
    SchedulesChanged,
    /// Something came in that the assistant handles, or it has done something about it, see [`handling`].
    HandlingChanged,
    IdeasChanged,
    /// What this person has of a project is different, such as its folder. What everybody has of it is a topic of
    /// [`Changed`](crate::Changed).
    ProjectsChanged,
    /// One of this person's computers is on or off now, or allows something else.
    ComputersChanged,
    /// The person has signed in to a website or removed one, or the AI has used one.
    WebsitesChanged,
    /// Something is allowed for good now, or not any more.
    PermissionsChanged,
    #[serde(other)]
    Unknown,
}
