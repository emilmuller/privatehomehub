//! What the pretended AI notices by itself: something for the winter break for the whole household, and something that
//! turns out to be settled for whoever asks, then nothing more. If it may act, it adds the ski boots without asking.
//!
//! When somebody writes that the oat milk is gone, it wants to put that on the shopping list. And there is a lot in a note
//! about a new dentist: an appointment and a contact here, and what [`kept`] and [`to_do`] find in it.

use jiff::{ToSpan, ZonedDateTime, civil::Date};
use serde_json::json;

use crate::pretend_ai::Say;

const BOOTS: &str = "The family leaves for the mountains in a few weeks, and the ski boots of Emma and Leo are from last \
    winter. Find out whether they still fit, and when there is time to try them on.";
const PLUMBER: &str =
    "The plumber was there on Thursday, and there is no bill yet. Find out whether one has come by mail.";

const MILK: &str = "The oat milk is gone, someone wrote. Put it on the shopping list, unless it is there already.";

const DENTIST: &str = "Someone wrote that Leo has a new dentist, with a first appointment and a phone number. Put the \
    appointment in the family calendar with a reminder, and add the dentist to the contacts, unless they are there.";

/// What the pretended AI can do because of what it noticed or read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    Boots,
    Bill,
    Milk,
    Dentist,
}

impl Task {
    fn of(text: &str) -> Self {
        match () {
            () if text.contains("oat milk") => Self::Milk,
            () if text.contains("new dentist") => Self::Dentist,
            () if text.contains("ski boots") => Self::Boots,
            () => Self::Bill,
        }
    }
}

/// What follows from something that somebody wrote for everyone at home.
pub fn follows(facts: &str) -> Say {
    let written = facts.rsplit("<written").next().unwrap_or_default();
    let text = match Task::of(written) {
        Task::Milk => MILK,
        Task::Dentist => DENTIST,
        Task::Boots | Task::Bill => "nothing",
    };
    Say { text, ..Say::default() }
}

/// What a note says that people want to know again.
pub fn kept(said: &str) -> Option<&'static str> {
    said.contains("new dentist").then_some("Leo's dentist is Dr. Lund")
}

/// Who has to do something because of a note, until when, and what.
pub fn to_do(said: &str) -> Option<String> {
    let day_before = first_visit().saturating_sub(1.day());
    said.contains("new dentist").then(|| format!("Bob Berg | {day_before} | Fill in the form for Leo's dentist"))
}

/// The next 14 January, which the note says.
fn first_visit() -> Date {
    let today = ZonedDateTime::now().date();
    let day = Date::constant(today.year(), 1, 14);
    if day > today { day } else { day.saturating_add(1.year()) }
}

/// What there is to look into, from everything that is new and coming up.
pub fn noticed(facts: &str) -> Say {
    // Everything is in small letters here.
    let is_for_all = facts.contains("you work for everyone at home");
    let text = match () {
        () if is_for_all && !facts.contains("ski boots") => BOOTS,
        () if !is_for_all && !facts.contains("plumber was there") => PLUMBER,
        () => "nothing",
    };
    Say { text, ..Say::default() }
}

/// Looks into it: what the AI was told to look into, and how often it was asked since.
pub fn look_into(task: &str, turn: usize, may_act: bool) -> Say {
    let task = Task::of(task);
    match task {
        Task::Milk => return milk(turn, may_act),
        Task::Dentist => return dentist(turn, may_act),
        Task::Boots | Task::Bill => {}
    }
    let is_about_boots = task == Task::Boots;
    match turn {
        0 => {
            let words = if is_about_boots { "%mountains%" } else { "%plumber%" };
            let sql =
                format!("select name, starts, ends from events join entities using (id) where name ilike '{words}'");
            Say {
                thinking: "Checking first whether this is true and still open.",
                calls: vec![("query", json!({ "database": "home", "sql": sql }))],
                ..Say::default()
            }
        }
        1 if is_about_boots && may_act => Say { thinking: "This can be undone, so there is no need to ask.", ..add() },
        2 if is_about_boots && may_act => Say {
            calls: vec![(
                "report",
                json!({
                    "title": "Trying on the ski boots is on Sunday's calendar",
                    "text": "You leave for the mountains in four weeks, and the shop needs about a week to exchange \
                             boots that are too small.",
                }),
            )],
            ..Say::default()
        },
        1 if is_about_boots => Say {
            calls: vec![(
                "suggest",
                json!({
                    "title": "Try on the ski boots this Sunday?",
                    "text": "You leave for the mountains in four weeks. Emma and Leo have grown since last winter, \
                             and the shop needs about a week to exchange boots. Everyone is at home on Sunday from 10 \
                             to 11.",
                    "button": "Add to calendar",
                    "plan": "Add “Try on the ski boots” to the family calendar, this Sunday from 10 to 11."
                }),
            )],
            ..Say::default()
        },
        _ => Say { text: "The bill came by email on Friday and is paid.", ..Say::default() },
    }
}

fn milk(turn: usize, may_act: bool) -> Say {
    let is_there = "select name, done_at from to_dos where name ilike '%oat milk%'";
    let (tool, input) = match turn {
        0 => ("query", json!({ "database": "home", "sql": is_there })),
        1 if may_act => return add_milk(),
        2 if may_act => {
            let text = "It wasn't on the list yet.";
            ("report", json!({ "title": "Oat milk is on the shopping list", "text": text }))
        }
        1 => (
            "suggest",
            json!({
                "title": "Add oat milk to the shopping list?",
                "text": "It isn't on the list yet.",
                "button": "Add oat milk",
                "plan": "Add “Oat milk” to the shopping list of the family.",
            }),
        ),
        _ => return Say { text: "It is on the list.", ..Say::default() },
    };
    Say { calls: vec![(tool, input)], ..Say::default() }
}

fn dentist(turn: usize, may_act: bool) -> Say {
    let is_there = "select kind, name from entities where name ilike '%dentist%' or name ilike '%lund%'";
    let (tool, input) = match turn {
        0 => ("query", json!({ "database": "home", "sql": is_there })),
        1 | 2 if may_act => return add_dentist(turn - 1),
        3 if may_act => {
            let text = "The first appointment is on 14 January at 10, with a reminder the day before. Dr. Lund is in the \
                        contacts with the phone number.";
            ("report", json!({ "title": "Leo's dentist is in the calendar and the contacts", "text": text }))
        }
        1 => (
            "suggest",
            json!({
                "title": "Add Leo's appointment and the dentist?",
                "text": "The appointment on 14 January at 10 goes in the family calendar, with a reminder the day before. \
                         Dr. Lund goes in the contacts.",
                "button": "Add both",
                "plan": "Add the new dentist: “Leo at the dentist” to the family calendar on 14 January at 10 with a \
                         reminder the day before, and Dr. Lund to the contacts of the family.",
            }),
        ),
        _ => return Say { text: "They are there.", ..Say::default() },
    };
    Say { calls: vec![(tool, input)], ..Say::default() }
}

/// First the appointment, then the contact.
fn add_dentist(step: usize) -> Say {
    let (tool, input) = match step {
        0 => (
            "save_event",
            json!({
                "calendar": "Family", "title": "Leo at the dentist", "start": format!("{}T10:00", first_visit()),
                "people": ["Leo"], "reminders": [24 * 60],
            }),
        ),
        _ => {
            let sql = "with thing as (insert into entities (kind, name) values ('contact', 'Dr. Lund') returning id)
                insert into contacts (id, about, phones)
                select id, 'Leo''s dentist', '[{\"label\": \"\", \"value\": \"22 33 44 55\"}]' from thing";
            let summary = "Adding Dr. Lund to the contacts";
            ("change_data", json!({ "database": "home", "summary": summary, "statements": [sql] }))
        }
    };
    Say { calls: vec![(tool, input)], ..Say::default() }
}

fn add_milk() -> Say {
    let sql = "insert into to_dos (list, name)
        select id, 'Oat milk' from to_do_lists where kind = 'shopping' order by id limit 1 returning name";
    let input = json!({ "database": "home", "summary": "Adding oat milk to the shopping list", "statements": [sql] });
    Say { calls: vec![("change_data", input)], ..Say::default() }
}

fn add() -> Say {
    let sql = "with sunday as (select date_trunc('week', now()::timestamp) + interval '6 days' as day),
        thing as (insert into entities (kind, name) values ('event', 'Try on the ski boots') returning id)
        insert into events (id, calendar_id, starts, ends, notes)
        select thing.id, (select c.id from calendars c join entities e using (id) where e.name = 'Family' limit 1),
            day + interval '10 hours', day + interval '11 hours', 'Emma and Leo, before the winter break'
        from thing, sunday";
    let input = json!({ "database": "home", "summary": "Adding the ski boots to the calendar", "statements": [sql] });
    Say { calls: vec![("change_data", input)], ..Say::default() }
}

/// They pressed the button.
pub fn wanted(turn: usize, plan: &str) -> Say {
    match (Task::of(plan), turn) {
        (Task::Milk, 0) => add_milk(),
        (Task::Milk, _) => Say { text: "Oat milk is on the shopping list.", ..Say::default() },
        (Task::Dentist, 0 | 1) => add_dentist(turn),
        (Task::Dentist, _) => Say {
            text: "The appointment is in the family calendar, with a reminder the day before. Dr. Lund is in the contacts.",
            ..Say::default()
        },
        (Task::Boots | Task::Bill, 0) => add(),
        (Task::Boots | Task::Bill, _) => Say {
            text: "It's in the family calendar: Sunday from 10 to 11. If a boot is too small, I'll check which shop \
                   has the right size.",
            ..Say::default()
        },
    }
}
