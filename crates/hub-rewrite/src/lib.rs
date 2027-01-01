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

pub use home::Home;
use plan::Plan;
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

/// The automation as it would be here. `code` is as it was in the files of Home Assistant, with its blueprint.
pub fn rewrite(code: &str, names: &[Name], home: &Home) -> Option<Written> {
    let item = yaml::automation(code)?;
    let target = |name: &Name| {
        let things: Vec<_> = name.things.iter().map(|path| home.thing(path).cloned()).collect::<Option<_>>()?;
        let target = Target { as_one: in_code(&name.name), called: name.called.clone(), things };
        (!target.things.is_empty()).then(|| (name.name.clone(), target))
    };
    let targets: Targets = names.iter().filter_map(target).collect();
    let automation = Automation::new(&item, &targets);
    let plan = Plan::of(automation.rules()?, automation.mode()?)?;
    Some(Written { code: write::write(&plan), about: say::say(&plan, home) })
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
