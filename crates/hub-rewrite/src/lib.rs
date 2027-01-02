//! Writes simple automations of Home Assistant anew in TypeScript, without an AI: what happens when somebody presses a
//! button, a sensor notices something, or at a time of day. It writes what the assistant would write as well, and only if it
//! has understood everything. The assistant does the rest.

mod facts;
mod home;
mod plan;
mod say;
mod steps;
mod time;
mod write;
mod yaml;

use std::fmt;

pub use home::Home;
use plan::Plan;
use serde_json::{Map, Value};
use steps::{Automation, Target, Targets};

/// What a name in the old code is here.
#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    /// Such as `light.sofa`.
    pub name: String,
    /// What people called it there.
    pub called: String,
    /// How code gets at each device that it stands for, such as `sofaLamp`.
    pub things: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub code: String,
    /// What it does, in words for people.
    pub about: String,
}

/// What keeps the hub from writing one anew.
#[derive(Debug, Clone, PartialEq)]
pub enum Unknown {
    /// By its name in Home Assistant, as everything here.
    Trigger(String),
    Condition(String),
    Action(String),
    Device(String),
    /// Each part is known, but not what they do together.
    Together,
    /// Nobody can read it, such as without its blueprint.
    Code,
}

impl Unknown {
    /// For people who look at what was in their Home Assistant.
    pub fn words(&self) -> String {
        match self {
            Self::Trigger(name) => format!("The hub can't write its trigger “{name}” yet"),
            Self::Condition(name) => format!("The hub can't write its condition “{name}” yet"),
            Self::Action(name) => format!("The hub can't write its action “{name}” yet"),
            Self::Device(name) => format!("The hub doesn't have “{name}”"),
            Self::Together => "The hub can't write this combination of steps yet".into(),
            Self::Code => "The hub can't read its code".into(),
        }
    }
}

/// For logs, without what people have called something.
impl fmt::Display for Unknown {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = |name: &str| name.split_once('.').map_or(name, |(kind, _)| kind).to_owned();
        match self {
            Self::Trigger(name) => write!(to, "trigger {name}"),
            Self::Condition(name) => write!(to, "condition {name}"),
            Self::Action(name) if matches!(&*kind(name), "light" | "switch" | "fan" | "cover" | "lock") => {
                write!(to, "action {name}")
            }
            Self::Action(name) => write!(to, "action {}", kind(name)),
            Self::Device(name) => write!(to, "a {} that isn't here", kind(name)),
            Self::Together => to.write_str("combination of steps"),
            Self::Code => to.write_str("code"),
        }
    }
}

/// The automation as it would be here. `code` is as it was in the files of Home Assistant, with its blueprint.
pub fn rewrite(code: &str, names: &[Name], home: &Home) -> Result<Written, Unknown> {
    let item = yaml::automation(code).ok_or(Unknown::Code)?;
    let target = |name: &Name| {
        let things: Vec<_> = name.things.iter().map(|path| home.thing(path).cloned()).collect::<Option<_>>()?;
        let target = Target { as_one: in_code(&name.name), called: name.called.clone(), things };
        (!target.things.is_empty()).then(|| (name.name.clone(), target))
    };
    let targets: Targets = names.iter().filter_map(target).collect();
    let automation = Automation::new(&item, &targets);
    let rules = automation.rules().ok_or_else(|| automation.because())?;
    let plan = automation.mode().and_then(|mode| Plan::of(rules, mode)).ok_or(Unknown::Together)?;
    Ok(Written { code: write::write(&plan), about: say::say(&plan, home) })
}

/// How a scene sets each of its devices, by their names there. None if nobody can read it.
pub fn scene(code: &str) -> Option<Vec<(String, Map<String, Value>)>> {
    let mut item = yaml::automation(code)?;
    let Value::Object(entities) = item.remove("entities")? else { return None };
    let state = |(name, state)| match state {
        Value::Object(state) => (name, state),
        // In short, it only says the state.
        state => (name, Map::from_iter([("state".to_owned(), state)])),
    };
    Some(entities.into_iter().map(state).collect())
}

/// `light.living_room` is `livingRoom`.
fn in_code(name: &str) -> String {
    let mut words = name.split_once('.').map_or(name, |(_, name)| name).split('_').filter(|word| !word.is_empty());
    let mut all = words.next().unwrap_or("devices").to_owned();
    for word in words {
        let mut letters = word.chars();
        all.extend(letters.next().map(|first| first.to_ascii_uppercase()));
        all.push_str(letters.as_str());
    }
    if all.starts_with(|first: char| first.is_ascii_digit()) { format!("group{all}") } else { all }
}

#[cfg(test)]
mod tests;
