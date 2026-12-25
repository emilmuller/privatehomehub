//! A calendar that looks like a family lives with it, around whatever day it is today.

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{
        Location,
        calendar::*,
        screens::{Doing, Touch},
    },
};
use jiff::{ToSpan, ZonedDateTime, civil::Date};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::family::Family;

/// What a calendar is filled with: in which week from this one, and what somebody would type on the Monday of it.
pub type Plans = &'static [(i32, &'static str)];

const FAMILY: Plans = &[
    (-20, "Pizza night every Friday at 6pm"),
    (-20, "Clean the house every other Saturday 10:00-11:30"),
    (-3, "Parents' evening on Wednesday 19:00-20:30 at Hillside School"),
    (-2, "Dinner with Rose on Sunday at 5pm"),
    (-1, "Plumber on Thursday 8:00-10:00"),
    (0, "Movie night on Saturday 19:30-22:00"),
    (0, "Boiler service on Tuesday 9:00-10:00"),
    (1, "Lunch at Rose's place on Sunday 12:30-15:00"),
    (1, "Ice skating with Emma and Leo on Wednesday 14:00-16:00"),
    (2, "Photo day at the zoo on Saturday 10:00-15:00"),
    (3, "Book the summer house on Monday"),
    (4, "Winter break in the mountains from Saturday to next Friday"),
    (6, "The Larsens for dinner on Friday 18:30-22:00"),
    (9, "Lisbon from Thursday to Tuesday"),
];
const KIDS: Plans = &[
    (-20, "Swimming with Emma every Tuesday 17:00-18:00 at Riverside Pool"),
    (-20, "Football with Leo every Thursday 16:30-17:45"),
    (-20, "Piano lesson with Emma every Monday 16:00-16:45"),
    (-1, "Leo's class trip on Friday 8:30-14:00"),
    (0, "Dentist with Leo on Wednesday 14:15-15:00"),
    (0, "Playdate with Leo on Sunday 14:00-17:00"),
    (1, "Sleepover at Mia's from Monday to Tuesday"),
    (2, "Emma's recital on Thursday 18:00-19:30 at the Concert Hall"),
    (3, "Football cup with Leo on Saturday 9:00-16:00"),
];
const WORK: Plans = &[
    (-20, "Team meeting every Monday 9:30-10:00"),
    (-20, "Night shift every third Wednesday 22:00-23:59"),
    (-1, "Conference in Lisbon from Tuesday to Thursday"),
    (0, "Quarterly review on Tuesday 13:00-14:30"),
    (0, "Lunch with Priya on Wednesday 12:00-13:00"),
    (1, "Project deadline on Thursday"),
    (2, "Interview on Tuesday 11:00-12:00"),
];
const BOB_PERSONAL: Plans = &[
    (-20, "Run every Monday and Thursday 7:00-7:45"),
    (0, "Pick up Alice's present on Wednesday 16:45-17:30"),
    (1, "Doctor on Tuesday 10:30-11:00"),
    (2, "Guitar with Sam on Wednesday 20:00-22:00"),
];
const ALICE_PERSONAL: Plans =
    &[(-20, "Yoga every Wednesday 18:30-19:30"), (0, "Plan Bob's surprise party on Tuesday 20:00-21:00")];

/// What is on in the next days, whatever day of the week it is, and in how many: both parents are busy while Leo has to be
/// somewhere, which is for the hub to notice.
const SOON_KIDS: Plans = &[(1, "Judo with Leo today 17:00-18:00 at the Sports Hall")];
const SOON_WORK: Plans = &[(1, "Call with Boston today 16:30-18:00")];
const SOON_BOB: Plans = &[(1, "Physio today 16:45-17:45")];
/// Rose asks Bob, who has not answered yet.
const ASKED: Plans = &[(2, "Coffee at Rose's place with Bob today 15:00-16:30")];

/// What somebody would choose for events that have one of these in their title.
const ICONS: &[(&str, &str)] = &[
    ("Pizza", "🍕"),
    ("Movie", "🎬"),
    ("Dinner", "🍽️"),
    ("Ice skating", "⛸️"),
    ("mountains", "🏔️"),
    ("Lisbon", "✈️"),
    ("Swimming", "🏊"),
    ("Football", "⚽"),
    ("Piano", "🎹"),
    ("Dentist", "🦷"),
    ("Sleepover", "🛏️"),
    ("Conference", "✈️"),
    ("Yoga", "🧘"),
    ("Run", "🏃"),
    ("Guitar", "🎸"),
    ("Judo", "🥋"),
    ("Coffee", "☕"),
];

pub async fn fill(family: &Family) -> anyhow::Result<()> {
    let (bob, alice) = (&family.bob, &family.alice);
    let home = named(bob, "Family").await?;
    let kids = add(bob, Audience::Family, "Kids", "#F0803C", None, CalendarContent::Events).await?;
    let work = add(alice, Audience::Family, "Alice's work", "#12A383", Some("💼"), CalendarContent::Events).await?;
    let sky = ["full-moon", "new-moon", "hanukkah", "eid-al-fitr", "easter-sunday", "lunar-new-year", "diwali"];
    let sky = CalendarContent::SpecialDays { days: sky.map(Into::into).into() };
    add(bob, Audience::Family, "Moon and feasts", "#6D66E3", Some("🌙"), sky).await?;
    let both = CalendarContent::Combined { calendars: vec![home, kids] };
    add(bob, Audience::Family, "Family and kids", "#7A8794", None, both).await?;

    weather(bob, "Weather", None).await?;
    // Where Alice was for work, and somewhere without any sun this time of the year.
    for (address, latitude, longitude, country) in
        [("Lisboa, Portugal", 38.7223, -9.1393, "PT"), ("Longyearbyen, Svalbard", 78.2232, 15.6267, "SJ")]
    {
        let place = Location { address: address.into(), latitude, longitude, country: Some(country.into()) };
        let name = format!("Weather in {}", address.split(',').next().unwrap_or(address));
        weather(bob, &name, Some(place)).await?;
    }

    plan(bob, home, FAMILY).await?;
    plan(bob, kids, KIDS).await?;
    plan(alice, work, WORK).await?;
    plan(bob, named(bob, "Personal").await?, BOB_PERSONAL).await?;
    plan(alice, named(alice, "Personal").await?, ALICE_PERSONAL).await?;
    let today = ZonedDateTime::now().date();
    soon(bob, kids, today, SOON_KIDS, Reply::Yes).await?;
    soon(alice, work, today, SOON_WORK, Reply::Yes).await?;
    soon(bob, named(bob, "Personal").await?, today, SOON_BOB, Reply::Yes).await?;
    soon(&family.rose, home, today, ASKED, Reply::Waiting).await?;
    let jaipur = Location {
        address: "Jaipur, Rajasthan, India".into(),
        latitude: 26.9155,
        longitude: 75.819,
        country: Some("IN".into()),
    };
    bob.add_world_place(&jaipur).await?;
    let ready = |country: &str, region: Option<&str>, kind: Option<&str>| CalendarContent::Holidays {
        country: Some(country.into()),
        region: region.map(Into::into),
        kind: kind.map(Into::into),
    };
    let there = ready("IN", Some("RJ"), None);
    add(bob, Audience::Family, "Holidays in Rajasthan", "#F0803C", Some("🇮🇳"), there).await?;
    add(bob, Audience::Family, "Flag days", "#E5534B", Some("🇳🇴"), ready("NO", None, Some("flag-days"))).await?;
    to_do(bob).await
}

/// What there is to do, who does it, how many days from now, how often, and whether it is done.
const TASKS: &[(&str, &str, Option<i32>, &str, bool)] = &[
    ("Sort the recycling", "Emma", Some(-1), "", true),
    ("Take out the bins", "Leo", Some(0), "7 days", false),
    ("Bring back the library books", "Bob", Some(-1), "", false),
    ("Wrap the presents", "Alice", Some(1), "", false),
    ("Bake ginger biscuits", "Rose", Some(1), "", true),
    ("Water the plants", "Emma", Some(3), "3 days", false),
    ("Fix the hall lamp", "Bob", None, "", false),
];
const SHOPPING: &str = "Milk, Eggs, Ground coffee, Oranges, Wrapping paper, Batteries";

/// Fills the lists the way people do, which also puts what has a day into the calendar.
async fn to_do(session: &Session) -> anyhow::Result<()> {
    let screens = session.screens().await?;
    let screen = screens.into_iter().find(|screen| screen.name == "To-do").map(|screen| screen.id);
    let screen = screen.ok_or_else(|| anyhow::anyhow!("there is no page for lists"))?;
    let run = async |action: &str, state: Value, values: Value| {
        let doing = Doing { action: action.into(), with: Default::default(), values: serde_json::from_value(values)? };
        let touch = Touch { act: Some(doing), state: serde_json::from_value(state)?, ..Touch::default() };
        anyhow::Ok(serde_json::to_value(session.screen(screen, &touch).await?)?)
    };
    let people = session.people().await?;
    let today = ZonedDateTime::now().date();
    let look = serde_json::to_value(session.screen(screen, &Touch::default()).await?)?;
    let list = |name: &str| find(&look, name, "/press/set/list").ok_or_else(|| anyhow::anyhow!("no list {name}"));
    let (chores, shopping) = (list("Chores")?, list("Shopping")?);
    for (name, who, days, every, done) in TASKS {
        let look = run("add", json!({ "list": chores }), json!({ "list": chores, "name": name })).await?;
        let Some(id) = find(&look, name, "/check/run/with/id") else { continue };
        let who = people.iter().map(|person| &person.person).find(|person| person.name.starts_with(who));
        let due = days.map(|days| today.saturating_add(days.days()).to_string());
        let task = json!({ "id": id, "name": name, "who": who.map(|who| who.id), "due": due, "every": every });
        run("change", json!({}), task).await?;
        if *done {
            run("tick", json!({}), json!({ "id": id, "done": true })).await?;
        }
    }
    let look = run("add", json!({ "list": shopping }), json!({ "list": shopping, "name": SHOPPING })).await?;
    if let Some(id) = find(&look, "Oranges", "/check/run/with/id") {
        run("tick", json!({}), json!({ "id": id, "done": true })).await?;
    }
    Ok(())
}

/// What is at this place in the item with this title.
fn find(look: &Value, title: &str, place: &str) -> Option<Value> {
    match look {
        Value::Object(item) if item.get("title").is_some_and(|known| known == title) => look.pointer(place).cloned(),
        Value::Object(parts) => parts.values().find_map(|part| find(part, title, place)),
        Value::Array(parts) => parts.iter().find_map(|part| find(part, title, place)),
        _ => None,
    }
}

/// Without a place it is about home.
async fn weather(session: &Session, name: &str, place: Option<Location>) -> anyhow::Result<Uuid> {
    let options = place.map_or_else(|| json!({}), |place| json!({ "place": place }));
    let content = CalendarContent::Provided { by: "weather".into(), options };
    add(session, Audience::Family, name, "#2F7FE0", Some("🌤"), content).await
}

pub async fn named(session: &Session, name: &str) -> anyhow::Result<Uuid> {
    let calendars = session.calendars().await?;
    let found = calendars.into_iter().find(|calendar| calendar.details.name == name);
    Ok(found.ok_or_else(|| anyhow::anyhow!("there is no calendar called {name}"))?.id)
}

pub async fn add(
    session: &Session,
    audience: Audience,
    name: &str,
    color: &str,
    icon: Option<&str>,
    content: CalendarContent,
) -> anyhow::Result<Uuid> {
    let details = CalendarDetails {
        name: name.into(),
        description: String::new(),
        color: color.into(),
        icon: icon.map(Into::into),
        // The hub finds out from the name.
        people: vec![],
        content,
    };
    Ok(session.add_calendar(&NewCalendar { audience, details }).await?.id)
}

pub async fn plan(session: &Session, calendar: Uuid, plans: Plans) -> anyhow::Result<()> {
    let today = ZonedDateTime::now().date();
    let monday = today - i32::from(today.weekday().to_monday_zero_offset()).days();
    for (week, text) in plans {
        write_down(session, calendar, monday + (7 * week).days(), text, Reply::Yes).await?;
    }
    Ok(())
}

async fn soon(session: &Session, calendar: Uuid, today: Date, plans: Plans, reply: Reply) -> anyhow::Result<()> {
    for (days, text) in plans {
        write_down(session, calendar, today + days.days(), text, reply).await?;
    }
    Ok(())
}

/// Somebody types `text` on `day` into the calendar with this name.
pub async fn put(session: &Session, calendar: &str, day: Date, text: &str) -> anyhow::Result<()> {
    let all = session.calendars().await?;
    let calendar = all.iter().find(|one| one.details.name == calendar).context("there is no such calendar")?;
    write_down(session, calendar.id, day, text, Reply::Yes).await
}

/// `text` is typed on `day`, and whoever is in it has said `reply`.
async fn write_down(session: &Session, calendar: Uuid, day: Date, text: &str, reply: Reply) -> anyhow::Result<()> {
    let draft = read(session, day, text).await?;
    let reminders = if matches!(draft.when, When::Times { .. }) { vec![30] } else { vec![] };
    let people = draft.people.into_iter().map(|person| Participant { person, reply }).collect();
    let icon = ICONS.iter().find(|(word, _)| draft.title.contains(word)).map(|(_, icon)| (*icon).into());
    let event = EventDetails {
        calendar,
        title: draft.title,
        when: draft.when,
        repeat: draft.repeat,
        location: draft.location,
        notes: String::new(),
        color: None,
        icon,
        busy: true,
        status: EventStatus::Confirmed,
        reminders,
        people,
        about: vec![],
        meeting: None,
    };
    session.add_event(&event).await?;
    Ok(())
}

async fn read(session: &Session, day: Date, text: &str) -> anyhow::Result<EventDraft> {
    let typed =
        ReadText { text: text.into(), now: day.at(0, 0, 0, 0), time_zone: hub_client::time_zone(), clock_24: true };
    Ok(session.read_event(&typed).await?)
}
