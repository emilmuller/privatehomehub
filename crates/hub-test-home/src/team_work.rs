//! A long job for the assistant and four helpers, so that there is something to watch: they work for a minute or two, write
//! to each other, and one of them needs a yes. To see it, ask for "a week in Bergen".

use serde_json::{Value, json};

use crate::pretend_ai::Say;

/// It is in each task, so that a helper knows its part.
const PART: &str = "For the week in Bergen, find";

const TRAVEL: &str = "Trains and ferries";
const HOUSES: &str = "Places to stay";
const THINGS: &str = "Things to do";
const COSTS: &str = "Costs";

fn help(title: &str, what: &str, steps: [&str; 3]) -> (&'static str, Value) {
    let plan = steps.iter().map(|step| format!("- {step}")).collect::<Vec<_>>().join("\n");
    let task = format!("{PART} {what} for five people in July. Two of them are children.\n{plan}");
    ("delegate", json!({ "title": title, "task": task }))
}

/// Something that takes so many seconds.
fn look(seconds: u8, purpose: &str) -> (&'static str, Value) {
    let code = format!(
        "return hub.rows(\"home\", \"select count(*) as found from people, pg_sleep({seconds}) where at_home\")"
    );
    ("run_script", json!({ "purpose": purpose, "code": code }))
}

fn search(what: &str) -> (&'static str, Value) {
    ("search", json!({ "query": what }))
}

fn tell(to: Option<&str>, text: &str) -> (&'static str, Value) {
    ("tell", json!({ "to": to, "text": text }))
}

/// Something that needs a yes.
fn save(summary: &str) -> (&'static str, Value) {
    let add = "insert into to_dos (list, name, due)
               select id, 'Book the red house in Sandviken', current_date + 7 from to_do_lists order by id limit 1";
    let input = json!({ "database": "home", "summary": summary, "statements": [add], "mode": "preview" });
    ("change_data", input)
}

fn step(waits: u64, thinking: &'static str, calls: Vec<(&'static str, Value)>) -> Say {
    Say { waits, thinking, calls, ..Say::default() }
}

/// `asked` is what the person or the hub said last. `turn` counts from there, and `all` from the beginning.
pub fn turn(first: &str, asked: &str, turn: usize, all: usize, finished: usize) -> Option<Say> {
    let is_task = |words: &str| words.contains(&PART.to_lowercase());
    if is_task(first) {
        // The person wrote to it directly.
        if !is_task(asked) && turn == 0 {
            let text = "OK, I'll take that into account.";
            return Some(Say { waits: 1500, text, calls: vec![search("what the family likes")], ..Say::default() });
        }
        return Some(part(first, all));
    }
    let is_about = |words: &str| words.contains("a week in bergen");
    // What a helper writes to the chat while it works.
    let is_told = is_about(first) && asked.contains("message from “");
    if !is_about(asked) && !is_told {
        return None;
    }
    Some(match turn {
        0 if !is_told => Say {
            thinking: "Travel, a place to stay, things to do and the costs can be looked up separately.",
            text: "I'll split this up into four parts and put them together at the end.",
            calls: vec![
                help(TRAVEL, "the best way to travel", ["Trains", "Ferries", "Compare both"]),
                help(HOUSES, "a place to stay", ["Houses with a garden", "Hotels", "Pick three"]),
                help(THINGS, "things to do", ["Museums", "Hikes", "Rainy days"]),
                help(COSTS, "out what it costs", ["Travel", "House", "Food"]),
            ],
            ..Say::default()
        },
        _ if finished < 4 => {
            let text = match finished {
                0 => "All four are at work. I'll put it together when they're done.",
                1 => "One of the four is done.",
                2 => "Two of the four are done.",
                _ => "Only one is still working.",
            };
            Say { text, ..Say::default() }
        }
        _ => Say {
            text: "Take the train at 08:25 on 10 July and stay in the red house in Sandviken, which has a garden. With food \
                   and tickets, the week costs about 31,000 kroner.",
            ..Say::default()
        },
    })
}

fn part(task: &str, turn: usize) -> Say {
    let is = |words: &str| task.contains(words);
    match turn {
        _ if is("the best way to travel") => match turn {
            0 => step(1500, "Trains first, then the ferry.", vec![look(9, "Comparing the trains")]),
            1 => step(2500, "The 08:25 looks good.", vec![search("train tickets"), look(6, "Looking up the ferries")]),
            2 => step(
                1000,
                "The one with the costs needs the price.",
                vec![tell(Some(COSTS), "The train is 4,200 kroner for all five.")],
            ),
            3 => step(4000, "Comparing both.", vec![look(8, "Checking seats for five")]),
            _ => Say { text: "The train at 08:25 is best. It has a carriage with a play area.", ..Say::default() },
        },
        _ if is("a place to stay") => match turn {
            0 => step(3000, "Houses with a garden first.", vec![look(14, "Comparing houses with a garden")]),
            1 => step(2000, "They should see this before it's saved.", vec![save("Add a to-do to book the house")]),
            2 => step(1000, "", vec![tell(Some(COSTS), "The red house in Sandviken is 14,500 kroner for the week.")]),
            3 => step(3500, "Two more to choose from.", vec![look(10, "Comparing hotels")]),
            _ => Say {
                text: "The red house in Sandviken fits best. It has a garden and three bedrooms.",
                ..Say::default()
            },
        },
        _ if is("things to do") => match turn {
            0 => step(
                2000,
                "The aquarium, and something for rainy days.",
                vec![search("aquarium"), look(5, "Opening hours of the museums")],
            ),
            1 => step(1500, "", vec![look(7, "Hikes with small children")]),
            2 => step(3000, "", vec![look(4, "Ideas for rainy days")]),
            _ => Say {
                text: "The aquarium, the cable car to Fløyen and the science center for a rainy day.",
                ..Say::default()
            },
        },
        _ => match turn {
            0 => step(
                2500,
                "What did the last trips cost?",
                vec![search("holiday costs"), look(12, "Costs of the last trips")],
            ),
            1 => step(2000, "", vec![look(9, "Prices for food")]),
            2 => step(
                1500,
                "I need to know how much there is.",
                vec![tell(None, "Food is about 7,000 kroner for the week.")],
            ),
            3..=5 => step(2500, "Adding it up.", vec![look(8, "Adding up the costs")]),
            _ => Say { text: "About 31,000 kroner for all five, with food and tickets.", ..Say::default() },
        },
    }
}
