//! Lists that a family uses, on the page To-do: chores, shopping, and what to take along on trips of different kinds. One
//! trip is over, one is soon, one is from the calendar, one list only Bob sees, and one only the parents.

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{
        Audience, PersonSummary,
        homes::THINGS,
        screens::{Doing, Screen, Touch},
    },
};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::{Value, json};
use uuid::Uuid;

/// What there is to do, who does it or takes turns, how many days from now, how often, and whether it is done.
const TASKS: &[(&str, &[&str], Option<i32>, Often, bool)] = &[
    ("Sort the recycling", &["Emma"], Some(-1), Often::Once, true),
    ("Clean the toilet", &["Bob", "Alice", "Emma"], Some(0), Often::AfterDone("FREQ=WEEKLY"), true),
    ("Take out the bins", &["Leo", "Emma"], Some(0), Often::Weekly, false),
    ("Bring back the library books", &["Bob"], Some(-1), Often::Once, false),
    ("Vacuum the stairs", &["Alice", "Leo"], Some(-2), Often::AfterDone("FREQ=WEEKLY;INTERVAL=2"), false),
    ("Wrap the presents", &["Alice"], Some(1), Often::Once, false),
    ("Bake ginger biscuits", &["Rose"], Some(1), Often::Once, true),
    ("Water the plants", &["Emma"], Some(3), Often::AfterDone("FREQ=DAILY;INTERVAL=3"), false),
    ("Clear out the attic", &["Bob", "Alice"], Some(5), Often::Once, false),
    ("Replace the air filter", &["Bob"], Some(26), Often::AfterDone("FREQ=MONTHLY;INTERVAL=3"), false),
    ("Fix the hall lamp", &["Bob"], None, Often::Once, false),
];

enum Often {
    Once,
    /// On the day of the week that it is due.
    Weekly,
    AfterDone(&'static str),
}

const SHOPPING: &str = "Milk, Eggs, Ground coffee, Oranges, Wrapping paper, Batteries";

/// What is on a packing list, for whom, and whether it is packed.
type Things = &'static [(&'static str, &'static str, bool)];

const BEFORE: Things = &[
    ("Passports, Sun cream, First aid kit, Playing cards", "", true),
    ("Snorkel, Sun hat", "Leo", true),
    ("Swimsuit, E-reader", "Alice", true),
];
const SOON: Things = &[
    ("Sleeping bags, Board games", "", false),
    ("Something for breakfast", "", true),
    ("Guitar", "Bob", false),
    ("Teddy bear, Wellies", "Leo", true),
];
const IN_THE_CALENDAR: Things = &[
    ("First aid kit, Thermos", "", false),
    ("Playing cards", "", true),
    ("Ski boots, Goggles", "Emma", false),
    ("Ski boots, Helmet, Mittens", "Leo", false),
    ("Wool socks", "Alice", true),
];
const ONLY_BOB: Things = &[("The present for Alice, Running shoes", "", false), ("Book about sourdough", "", true)];

pub async fn fill(session: &Session) -> anyhow::Result<()> {
    let page = Page::open(session).await?;
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days()).to_string();

    let chores = page.list("Chores").await?;
    for (name, people, days, often, done) in TASKS {
        let look = page.add(&chores, name, None).await?;
        let Some(tick) = find(&look, name, TICK) else { continue };
        let people: Vec<Uuid> = people.iter().filter_map(|name| page.id_of(name)).collect();
        let due = days.map(|days| today.saturating_add(days.days()));
        let repeat = match often {
            Often::Once => None,
            Often::Weekly => due.map(|due| {
                let day = due.strftime("%a").to_string()[..2].to_uppercase();
                json!({ "type": "rule", "rule": format!("FREQ=WEEKLY;BYDAY={day}") })
            }),
            Often::AfterDone(rule) => Some(json!({ "type": "rule", "rule": rule, "after_done": true })),
        };
        let task = json!({ "id": tick["id"], "name": name, "people": people, "due": due, "repeat": repeat });
        page.run("change", task).await?;
        if *done {
            page.run("tick", json!({ "id": tick["id"], "done": true })).await?;
        }
    }
    let look = page.add(&page.list("Shopping").await?, SHOPPING, None).await?;
    if let Some(tick) = find(&look, "Oranges", TICK) {
        page.run("tick", tick).await?;
    }

    page.pack("A week on Crete", Some((on(-171), on(-164))), BEFORE).await?;
    page.pack("Weekend with the Larsens", Some((on(8), on(10))), SOON).await?;
    page.pack_for("mountains", IN_THE_CALENDAR).await?;
    page.private()?.pack_for("mountains", ONLY_BOB).await
}

/// Bob begins a list alone and then shows it to the others who should know.
pub async fn for_a_surprise(session: &Session, who: Audience) -> anyhow::Result<()> {
    let page = Page::open(session).await?.private()?;
    let list = json!({ "name": "Leo's birthday", "kind": "tasks", "starts": null, "ends": null });
    let list = page.run("create", list).await?["state"]["list"].take();
    let things = [
        ("Order the cake", false),
        ("Invite the judo club", false),
        ("Hide the bicycle", true),
        ("Buy candles", false),
    ];
    for (name, done) in things {
        let look = page.add(&list, name, None).await?;
        if let Some(tick) = find(&look, name, TICK).filter(|_| done) {
            page.run("tick", tick).await?;
        }
    }
    let list = list.as_str().context("the list has no id")?;
    session.show_to(THINGS, list, who).await?;
    Ok(())
}

/// What ticking off a thing passes on.
const TICK: &str = "/check/run/with";

/// The page, used the way people do. That also puts what has a day into the calendar.
struct Page<'a> {
    session: &'a Session,
    screen: Screen,
    people: Vec<PersonSummary>,
}

impl<'a> Page<'a> {
    async fn open(session: &'a Session) -> anyhow::Result<Self> {
        let screens = session.screens().await?;
        let screen = screens.into_iter().find(|screen| screen.name == "To-do").context("there is no page for lists")?;
        Ok(Self { session, screen, people: session.people().await? })
    }

    /// The same page with the lists that only this person sees.
    fn private(mut self) -> anyhow::Result<Self> {
        self.screen.id = self.screen.mine().context("nobody has lists of their own")?;
        Ok(self)
    }

    fn id_of(&self, name: &str) -> Option<Uuid> {
        let known = |person: &&PersonSummary| !name.is_empty() && person.person.name.starts_with(name);
        self.people.iter().find(known).map(|person| person.person.id)
    }

    async fn look(&self) -> anyhow::Result<Value> {
        look(self.session, self.screen.id, &Touch::default()).await
    }

    async fn list(&self, name: &str) -> anyhow::Result<Value> {
        find(&self.look().await?, name, "/press/set/to/list").with_context(|| format!("there is no list {name}"))
    }

    /// Does something, and shows the list it is about.
    async fn run(&self, action: &str, with: Value) -> anyhow::Result<Value> {
        let state = [("list".to_owned(), with["list"].clone())].into_iter().collect();
        let doing = Doing {
            action: action.into(),
            with: serde_json::from_value(with)?,
            values: Default::default(),
            of: None,
            at: None,
        };
        look(self.session, self.screen.id, &Touch { act: Some(doing), state, ..Touch::default() }).await
    }

    async fn add(&self, list: &Value, names: &str, who: Option<Uuid>) -> anyhow::Result<Value> {
        self.run("add", json!({ "list": list, "name": names, "who": who })).await
    }

    async fn pack(&self, trip: &str, days: Option<(String, String)>, things: Things) -> anyhow::Result<()> {
        let (starts, ends) = days.unzip();
        let list = json!({ "name": trip, "kind": "packing", "starts": starts, "ends": ends });
        let look = self.run("create", list).await?;
        self.put(&json!({ "list": look["state"]["list"] }), things).await
    }

    /// For a trip that is in the calendar, if there is one with this word.
    async fn pack_for(&self, trip: &str, things: Things) -> anyhow::Result<()> {
        // The first thing begins the list.
        let event = item(&self.look().await?, &|title| title.contains(trip), "/press/set/to/trip");
        let Some(event) = event else { return Ok(()) };
        self.put(&json!({ "event": event }), things).await
    }

    /// `into` says which list.
    async fn put(&self, into: &Value, things: Things) -> anyhow::Result<()> {
        for (names, who, packed) in things {
            let mut thing = into.clone();
            (thing["name"], thing["who"]) = (json!(names), json!(self.id_of(who)));
            let look = self.run("add", thing).await?;
            for name in names.split(", ").filter(|_| *packed) {
                if let Some(tick) = find(&look["parts"], name, TICK) {
                    self.run("tick", tick).await?;
                }
            }
        }
        Ok(())
    }
}

/// The AI once made a page for shopping, before there were lists. What is still to buy goes on the list, and nobody
/// sees two of them. The page can be restored under Customize.
pub async fn move_shopping(session: &Session) -> anyhow::Result<()> {
    let is_former = |name: &str, about: &str| name == "Shopping" && about == "What to buy";
    let screens = session.screens().await?;
    let Some(former) = screens.iter().find(|screen| is_former(&screen.name, &screen.about)) else { return Ok(()) };
    let look = look(session, former.id, &Touch::default()).await?;
    let mut open = Vec::new();
    unticked(&look, &mut open);
    if !open.is_empty() {
        let page = Page::open(session).await?;
        page.add(&page.list("Shopping").await?, &open.join(", "), None).await?;
    }
    session.remove_screen(former.id).await?;
    Ok(())
}

async fn look(session: &Session, screen: Uuid, touch: &Touch) -> anyhow::Result<Value> {
    Ok(serde_json::to_value(session.screen(screen, touch).await?)?)
}

/// What is at this place in the item with this title.
fn find(look: &Value, title: &str, place: &str) -> Option<Value> {
    item(look, &|known| known == title, place)
}

fn item(look: &Value, is_it: &impl Fn(&str) -> bool, place: &str) -> Option<Value> {
    let inside = |value: &Value| item(value, is_it, place);
    match look {
        Value::Object(thing) if thing.get("title").and_then(Value::as_str).is_some_and(is_it) => {
            look.pointer(place).cloned().or_else(|| thing.values().find_map(inside))
        }
        Value::Object(parts) => parts.values().find_map(inside),
        Value::Array(parts) => parts.iter().find_map(inside),
        _ => None,
    }
}

/// The titles of everything that is not ticked off.
fn unticked(look: &Value, into: &mut Vec<String>) {
    match look {
        Value::Object(item) if item.get("checked") == Some(&Value::Bool(false)) => {
            into.extend(item.get("title").and_then(Value::as_str).map(str::to_owned));
        }
        Value::Object(parts) => parts.values().for_each(|part| unticked(part, into)),
        Value::Array(parts) => parts.iter().for_each(|part| unticked(part, into)),
        _ => {}
    }
}
