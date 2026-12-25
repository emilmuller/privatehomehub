//! What the pretend AI designs itself, to see that a design looks right in the app: a ticket that it saves, a timer, times
//! that count down, sliders, shapes to press and words on a photo.

use hub_client::{
    Session,
    protocol::ai::{Answer, NewConversation},
};
use serde_json::{Value, json};

use crate::{pretend_ai::Say, projects::wait};

/// One chat with all of them.
pub async fn fill(owner: &Session) -> anyhow::Result<()> {
    let id = owner.ai().start(&NewConversation::default()).await?.id;
    for question in [
        "Can you show our flight to Lisbon like a boarding pass?",
        "How long does the bread need?",
        "When is the next bus?",
        "What would the mortgage cost us each month?",
        "Who sits where on Saturday?",
        "Write a postcard to Grandma",
    ] {
        owner.ai().say(id, question).await?;
        wait(owner, id).await?;
        // It asks before everyone at home gets the element.
        for call in owner.ai().conversation(id).await?.calls {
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
        () if about("sits where") => {
            ("Here's a first plan, with the children next to each other.", "Who sits where", {
                include_str!("designs/table.js")
            })
        }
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
