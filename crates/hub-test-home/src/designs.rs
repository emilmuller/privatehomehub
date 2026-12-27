//! What the pretend AI designs itself, to see that a design looks right in the app: a ticket and a week to tick off, which
//! it saves, a timer, times that count down, sliders, shapes to press, words on a photo, and buttons that do things in the app.

use hub_client::{
    Session,
    protocol::ai::{Answer, NewConversation},
};
use serde_json::{Value, json};

use crate::{pretend_ai::Say, projects::wait};

/// One chat with all of them, and one with programs that run on the device.
pub async fn fill(owner: &Session) -> anyhow::Result<()> {
    ask_all(
        owner,
        &[
            "Can you make a game of snake?",
            "I want to make a beat",
            "How does gravity work?",
            "Does the new sofa fit in the living room?",
            "Can you make a puzzle out of our photo from the Alps?",
            "Can you make a really cool animation?",
        ],
    )
    .await?;
    let questions = [
        "Can you show our flight to Lisbon like a boarding pass?",
        "How long does the bread need?",
        "When is the next bus?",
        "What would the mortgage cost us each month?",
        "What do we need for pancakes for eight on Sunday?",
        "Who sits where on Saturday?",
        "Leo is ill, so we can't go to Rose on Saturday. Who needs to know?",
        "Write a postcard to Grandma",
        "Can you help Emma keep up her reading?",
    ];
    ask_all(owner, &questions).await
}

async fn ask_all(owner: &Session, questions: &[&str]) -> anyhow::Result<()> {
    let id = owner.ai().start(&NewConversation::default()).await?.id;
    for &question in questions {
        owner.ai().say(id, question).await?;
        wait(owner, id).await?;
        // It asks before everyone at home gets something. More than once for a table, an element and what uses it.
        while let Some(call) =
            owner.ai().conversation(id).await?.calls.into_iter().find(|call| call.waits_for.is_some())
        {
            owner.ai().answer(call.id, &Answer::AllowOnce).await?;
            wait(owner, id).await?;
        }
    }
    Ok(())
}

/// The answer to a question about one of them.
pub fn turn(question: &str, turn: usize) -> Option<Say> {
    let about = |word: &str| question.contains(word);
    let (text, title, code) = match () {
        () if about("boarding pass") => return Some(boarding_pass(turn)),
        () if about("keep up her reading") => return Some(habit_week(turn)),
        () if about("bread") => (
            "The bread has been in the oven for nine minutes. Turn it when the ring is a little more than half empty.",
            "Bread in the oven",
            include_str!("designs/oven.js"),
        ),
        () if about("next bus") => {
            ("The 31 to Fornebu is the next one. You need three minutes to the stop.", "Next buses", {
                include_str!("designs/buses.js")
            })
        }
        () if about("mortgage") => (
            "It depends most on how long you take. Move the sliders to compare.",
            "The mortgage",
            include_str!("designs/mortgage.js"),
        ),
        () if about("pancakes") => (
            "This is enough for eight. Tick what you have, and add the rest to the list or ask Alice.",
            "Pancakes on Sunday",
            include_str!("designs/pancakes.js"),
        ),
        () if about("sits where") => {
            ("Here's a first plan, with the children next to each other.", "Who sits where", {
                include_str!("designs/table.js")
            })
        }
        () if about("game of snake") => {
            ("Click the board and use the arrow keys.", "Snake", include_str!("programs/snake.js"))
        }
        () if about("make a beat") => {
            ("Tap the squares. It remembers your beat.", "Beat maker", include_str!("programs/beat.js"))
        }
        () if about("gravity work") => (
            "Everything pulls on everything else. Launch a planet of your own to see what happens.",
            "Planets",
            include_str!("programs/planets.js"),
        ),
        () if about("new sofa fit") => (
            "It fits. Drag the furniture to try other places, and drag the floor to look around.",
            "The living room",
            include_str!("programs/room.js"),
        ),
        () if about("cool animation") => (
            "Northern lights over a cabin. Move the pointer across them.",
            "Northern lights",
            include_str!("programs/aurora.js"),
        ),
        () if about("puzzle out of") => (
            "Here it is, with 24 pieces. Every piece you place stays there until you shuffle them.",
            "A puzzle from the Alps",
            include_str!("programs/puzzle.js"),
        ),
        () if about("Who needs to know") => (
            "Rose, and Tom if they still get the cake. Both messages are ready.",
            "Messages about Saturday",
            include_str!("designs/cancel.js"),
        ),
        () if about("postcard") => ("", "A postcard", include_str!("designs/postcard.js")),
        () => return None,
    };
    let code = code.replace("NOW", &jiff::Timestamp::now().to_string());
    let show = json!({ "title": title, "place": "home", "code": code, "last": true });
    let thinking = "No ready-made part shows this well, so I design one.";
    Some(Say { thinking, text, calls: vec![("show", show)], ..Say::default() })
}

/// Looks at it first, saves it, and uses it.
fn boarding_pass(turn: usize) -> Say {
    let code = include_str!("designs/boarding_pass.js");
    let one = |name: &'static str, input: Value| vec![(name, input)];
    match turn {
        0 => Say {
            thinking: "There is no element for a flight yet. I design one and check how it looks.",
            calls: one("preview_design", json!({ "place": "home", "code": code })),
            ..Say::default()
        },
        1 => Say { calls: one("open_tools", json!({ "groups": ["show", "design"] })), ..Say::default() },
        2 => Say {
            calls: one(
                "save_element",
                json!({
                    "tag": "boarding-pass", "place": "home", "name": "Boarding pass", "icon": "plane",
                    "about": "A flight, with a countdown to boarding", "code": code, "why": "Added for the trip to Lisbon",
                }),
            ),
            ..Say::default()
        },
        _ => Say {
            text: "Here's your flight to Lisbon. I saved the boarding pass as an element, so other flights can use it, too.",
            calls: one(
                "show",
                json!({
                    "title": "Flight to Lisbon", "place": "home", "last": true,
                    "code": include_str!("designs/flight.js"),
                }),
            ),
            ..Say::default()
        },
    }
}

/// Makes a table, and an element that has its days in there.
fn habit_week(turn: usize) -> Say {
    let one = |name: &'static str, input: Value| vec![(name, input)];
    let tables = [
        "create table if not exists habit_days (habit text not null, person uuid not null references people, \
         day date not null, primary key (habit, person, day))",
        "comment on table habit_days is 'The days on which someone did what they want to keep up, such as reading.'",
        "insert into habit_days (habit, person, day) select 'Reading', id, current_date - n from people join entities e \
         using (id), unnest(array[1, 2, 3, 5, 6, 8]) n where e.name like 'Emma%' on conflict do nothing",
    ];
    match turn {
        0 => Say {
            thinking: "She needs something that is fun to tick off. Nothing keeps track of that yet, so I create a table \
                and an element that looks after its own days.",
            calls: one(
                "change_data",
                json!({ "database": "home", "summary": "Keep track of habits", "statements": tables }),
            ),
            ..Say::default()
        },
        1 => Say { calls: one("open_tools", json!({ "groups": ["show", "design"] })), ..Say::default() },
        2 => Say {
            calls: one(
                "save_element",
                json!({
                    "tag": "habit-week", "place": "home", "name": "Habit", "icon": "fire",
                    "about": "Something that someone keeps up, day by day", "code": include_str!("designs/habit_week.js"),
                    "why": "Added for Emma's reading", "trials": [{ "action": "tick", "on": "Reading" }],
                }),
            ),
            ..Say::default()
        },
        _ => Say {
            text: "Here's a week for Emma to tick off. Press a day when she has read, and the days in a row add up. \
                Everyone at home sees the same, and it can go on a page, too.",
            calls: one(
                "show",
                json!({
                    "title": "Emma's reading", "place": "home", "last": true,
                    "code": "const [emma] = sql`select id from people join entities using (id) where name like 'Emma%'`;\n\
                        return [html`<habit-week habit=\"Reading\" who=${emma.id} />`];",
                }),
            ),
            ..Say::default()
        },
    }
}
