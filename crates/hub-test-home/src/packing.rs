//! Trips of different kinds, each with what to take along: one that is over, one soon, one from the calendar, and
//! something that only Bob sees.

use anyhow::Context;
use hub_client::{
    Session,
    protocol::screens::{Doing, Look, Touch},
};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::family::Family;

/// What is on a list, for whom, and whether it is packed.
type Things = &'static [(&'static str, &'static str, bool)];

const BEFORE: Things = &[
    ("Passports, sun cream, first aid kit, playing cards", "", true),
    ("Snorkel, sun hat", "Leo", true),
    ("Swimsuit, e-reader", "Alice", true),
];
const SOON: Things = &[
    ("Sleeping bags, board games", "", false),
    ("Something for breakfast", "", true),
    ("Guitar", "Bob", false),
    ("Teddy bear, wellies", "Leo", true),
];
const IN_THE_CALENDAR: Things = &[
    ("First aid kit, thermos", "", false),
    ("Playing cards", "", true),
    ("Ski boots, goggles", "Emma", false),
    ("Ski boots, helmet, mittens", "Leo", false),
    ("Wool socks", "Alice", true),
];
const ONLY_BOB: Things = &[("The present for Alice, running shoes", "", false), ("Book about sourdough", "", true)];

pub async fn fill(family: &Family) -> anyhow::Result<()> {
    let bob = &family.bob;
    let screens = bob.screens().await?;
    let place = screens.iter().find(|screen| screen.name == "Packing").context("there is no place for packing")?;
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days()).to_string();

    let shared = Lists { session: bob, screen: place.id };
    shared.make("A week on Crete", Some((on(-171), on(-164))), BEFORE).await?;
    shared.make("Weekend with the Larsens", Some((on(8), on(10))), SOON).await?;
    shared.from_the_calendar("mountains", IN_THE_CALENDAR).await?;
    let mine = Lists { session: bob, screen: place.mine.context("Bob has no lists of their own")? };
    mine.from_the_calendar("mountains", ONLY_BOB).await
}

/// The program of the lists, used the way people do.
struct Lists<'a> {
    session: &'a Session,
    screen: Uuid,
}

impl Lists<'_> {
    async fn make(&self, name: &str, days: Option<(String, String)>, things: Things) -> anyhow::Result<()> {
        let (starts, ends) = days.unzip();
        let look = self.run(Map::new(), "create", json!({ "name": name, "starts": starts, "ends": ends })).await?;
        self.put(look, things).await
    }

    async fn from_the_calendar(&self, trip: &str, things: Things) -> anyhow::Result<()> {
        let look = serde_json::to_value(self.session.screen(self.screen, &Touch::default()).await?)?;
        let Some(begin) = offered(&look, trip) else { return Ok(()) };
        self.put(self.run(Map::new(), "begin", begin).await?, things).await
    }

    async fn put(&self, look: Look, things: Things) -> anyhow::Result<()> {
        let people = self.session.people().await?;
        let state = look.state;
        for (names, who, packed) in things {
            let who = people
                .iter()
                .map(|person| &person.person)
                .find(|person| !who.is_empty() && person.name.starts_with(who));
            let who = who.map(|who| who.id);
            let add = json!({ "list": state["list"], "name": names, "who": who });
            let look = serde_json::to_value(self.run(state.clone(), "add", add).await?)?;
            for name in names.split(", ").filter(|_| *packed) {
                if let Some(tick) = look.pointer("/parts").and_then(|parts| ticks(parts, name)) {
                    self.run(state.clone(), "tick", tick).await?;
                }
            }
        }
        Ok(())
    }

    async fn run(&self, state: Map<String, Value>, action: &str, with: Value) -> anyhow::Result<Look> {
        let doing = Doing { action: action.into(), with: serde_json::from_value(with)?, values: Map::new() };
        Ok(self.session.screen(self.screen, &Touch { state, act: Some(doing), ..Touch::default() }).await?)
    }
}

/// What the program passes on for the thing whose title has these words in it.
fn item(look: &Value, is_it: &impl Fn(&str) -> bool, does: &str) -> Option<Value> {
    let inside = |value: &Value| item(value, is_it, does);
    match look {
        Value::Object(thing) if thing.get("title").and_then(Value::as_str).is_some_and(is_it) => {
            look.pointer(does).cloned().or_else(|| thing.values().find_map(inside))
        }
        Value::Object(parts) => parts.values().find_map(inside),
        Value::Array(parts) => parts.iter().find_map(inside),
        _ => None,
    }
}

fn offered(look: &Value, trip: &str) -> Option<Value> {
    item(look, &|title| title.contains(trip), "/press/run/with")
}

fn ticks(look: &Value, name: &str) -> Option<Value> {
    item(look, &|title| title == name, "/check/run/with")
}
