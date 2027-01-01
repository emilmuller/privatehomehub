//! What the house does automatically: files that people and the assistant write in TypeScript. Each has rules, devices that
//! only exist in the hub, and values that people can set.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{Command, Device};
use crate::Audience;

/// The table with all versions of the automations, and with that the topic that says that one has changed.
pub const AUTOMATIONS: &str = "house_automations";
/// The topic for what they are doing, such as a rule that has just run.
pub const AUTOMATIONS_NOW: &str = "house_automations_now";

/// One of them, as the list shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    pub id: Uuid,
    /// What other files call it, as in `import { guests } from "./guests"`.
    #[serde(default)]
    pub file: String,
    pub name: String,
    /// What it does and why, in a sentence or two.
    #[serde(default)]
    pub about: String,
    /// Who can see and change it. What it does in the house reaches everyone.
    pub audience: Audience,
    pub state: AutomationState,
    /// Why it doesn't work, or what went wrong in it the last time.
    #[serde(default)]
    pub problem: Option<String>,
    /// The devices that it uses, by their ids in the hub.
    #[serde(default)]
    pub uses: Vec<Uuid>,
    /// The devices and values that it makes, by their ids in the hub.
    #[serde(default)]
    pub makes: Vec<Uuid>,
    /// When a rule in it last did something.
    #[serde(default)]
    pub ran_at: Option<Timestamp>,
    pub changed_at: Timestamp,
    /// The person who changed it last. Nobody if the hub did.
    #[serde(default)]
    pub changed_by: Option<Uuid>,
    #[serde(default)]
    pub by_assistant: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationState {
    On,
    /// Somebody has turned it off.
    Off,
    /// It can't run, see `problem`.
    Broken,
    /// The smart home isn't running, so nobody knows.
    #[default]
    #[serde(other)]
    Unknown,
}

/// Everything about one automation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationInside {
    pub automation: Automation,
    pub code: String,
    /// What is wrong in the code. It runs all the same if it's only about types.
    #[serde(default)]
    pub mistakes: Vec<Mistake>,
    #[serde(default)]
    pub rules: Vec<RuleNow>,
    /// The devices and values that it makes, if nobody else can see it. They are nowhere else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<Device>,
    /// What it did last, the newest first.
    #[serde(default)]
    pub did: Vec<RuleDid>,
    /// The newest first. The first one is what counts now.
    #[serde(default)]
    pub versions: Vec<AutomationVersion>,
    /// Of the home. The times in the rules mean this one, wherever the person is who looks at them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

/// Something in the code that is wrong. Lines and columns begin with 1.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mistake {
    pub line: u32,
    pub column: u32,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationVersion {
    pub id: Uuid,
    pub name: String,
    pub code: String,
    /// What is new in it, in one sentence.
    #[serde(default)]
    pub why: String,
    pub is_on: bool,
    pub at: Timestamp,
    #[serde(default)]
    pub by: Option<Uuid>,
    #[serde(default)]
    pub by_assistant: bool,
}

/// A rule in a file, and what it's doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleNow {
    pub kind: RuleKind,
    pub label: Option<String>,
    /// Where in the code it is.
    pub line: Option<u32>,
    /// It is in the middle of something, such as waiting for a door to close.
    pub is_running: bool,
    /// What a rule that keeps something wants it to be right now.
    pub keeps: Option<Reason>,
    /// When it will want something else in the coming day, if nothing happens but that the time goes on, and what.
    pub next: Option<Next>,
    /// Another automation wants something else for the same device and comes first. This is its name, or nothing in it if
    /// this person can't see that one.
    pub decided_by: Option<String>,
    pub times: u32,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    /// Why it failed the last time.
    pub problem: Option<String>,
    pub because: Vec<Reason>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// It does something each time that something becomes true.
    Whenever,
    Once,
    /// It has a device be the way that something else says.
    Keep,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Next {
    pub at: Timestamp,
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// Something that a rule depends on, and what that comes from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reason {
    pub label: Option<String>,
    /// For a state of a device: its id in the hub, its name, and which state, such as `isOn`.
    pub device: Option<Uuid>,
    pub device_name: Option<String>,
    pub state: Option<String>,
    /// Something that happens, such as a button being pressed. It has no value.
    pub is_event: bool,
    /// Null while nobody knows it.
    pub value: Value,
    pub unit: Option<String>,
    pub problem: Option<String>,
    pub since: Option<Timestamp>,
    /// When it will be something else, or will happen, if that is only a matter of time.
    pub changes_at: Option<Timestamp>,
    pub because: Vec<Reason>,
}

/// Something that a rule did, wrote down or failed with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleDid {
    pub at: Timestamp,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub is_problem: bool,
    #[serde(default)]
    pub words: String,
    /// The device that it told to do something, and what.
    #[serde(default)]
    pub device: Option<Uuid>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub command: Option<Command>,
}

/// To look whether code would work, without saving it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckAutomation {
    /// The one that it is for, if there is one already.
    #[serde(default)]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub audience: Audience,
    pub code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckedAutomation {
    pub mistakes: Vec<Mistake>,
    /// Why the types couldn't be checked, such as that the smart home isn't running.
    pub unchecked: Option<String>,
    /// The tests in the code. What is wrong with one that fails is in `mistakes`, too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<AutomationTest>,
}

/// A test in the code of an automation. It runs in a home that only exists for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationTest {
    /// The sentence that says what should happen.
    pub words: String,
    pub line: Option<u32>,
    /// Why it fails. None if it passes.
    pub problem: Option<FailedTest>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FailedTest {
    pub words: String,
    /// Where in the code it is.
    pub line: Option<u32>,
    /// What the clocks in the test showed then, such as `21:05`.
    pub clock: String,
    /// What had happened until then, such as `21:00: Hall lamp: on`.
    pub happened: Vec<String>,
}

/// A new automation, or a new version of one. What isn't said stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveAutomation {
    pub id: Option<Uuid>,
    pub name: Option<String>,
    pub about: Option<String>,
    pub code: Option<String>,
    pub is_on: Option<bool>,
    /// What is new, in one sentence.
    pub why: String,
    /// Only for a new one.
    pub audience: Option<Audience>,
    /// Saves it although the types don't fit. What isn't TypeScript at all is never saved.
    pub anyway: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedAutomation {
    /// None if nothing was saved because of the mistakes.
    #[serde(default)]
    pub automation: Option<Automation>,
    #[serde(default)]
    pub checked: CheckedAutomation,
}

/// To see what a change would do, without making it. What isn't said stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskPreview {
    /// The one that changes, if there is one already.
    pub id: Option<Uuid>,
    pub audience: Audience,
    pub code: Option<String>,
    pub is_on: Option<bool>,
    /// How many days to look back.
    pub days: Option<u32>,
}

/// What the automations would have done with everything that was recorded lately: the way they are, and after a change.
/// Nothing that somebody set by hand is in it where they decide, and readings such as temperatures are those of then.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preview {
    pub from: Timestamp,
    pub to: Timestamp,
    /// It took too long, and there is nothing after this moment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<Timestamp>,
    /// Those that the automation does something with, and those that are different because of it.
    pub devices: Vec<PreviewDevice>,
    pub messages: Vec<PreviewMessage>,
    /// What went wrong in the changed ones.
    pub problems: Vec<String>,
    /// Of the home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

impl Preview {
    /// Until when it knows what would have happened.
    pub fn end(&self) -> Timestamp {
        self.stopped_at.unwrap_or(self.to)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewDevice {
    /// Its id in the hub. None for one that isn't there yet.
    pub id: Option<Uuid>,
    pub name: String,
    pub kind: super::DeviceKind,
    /// Of its target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub is_different: bool,
    pub before: Vec<PreviewStep>,
    pub after: Vec<PreviewStep>,
}

/// How a device was from a moment on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewStep {
    pub at: Timestamp,
    /// It was told to do something at this moment that isn't a way to be, such as `start`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub does: Option<Command>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// A message that somebody would have got.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewMessage {
    pub at: Timestamp,
    /// The name of a person, or `everyone`.
    pub to: String,
    pub words: String,
    pub before: bool,
    pub after: bool,
}
