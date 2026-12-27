//! What came in the mail, and what the pretend AI makes of it.

use std::{fs, path::Path, time::Duration};

use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD};
use hub_client::{
    Session,
    protocol::{
        ai::{Content, ConversationState, EntryBody, NewConversation, NewMessage},
        papers::Accept,
    },
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::family::Family;

/// The made-up letters that measure how well a model reads.
macro_rules! letter {
    ($name:literal) => {
        ($name, include_bytes!(concat!("../../hub-papers/letters/made/", $name)))
    };
}
const LETTERS: &[(&str, &[u8])] =
    &[letter!("engineer-visit.txt"), letter!("football-season.eml"), letter!("birthday-party.jpg")];

/// Bob gives them to the assistant, each in a conversation of its own.
pub async fn hand_in(family: &Family, scratch: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(scratch)?;
    let bob = &family.bob;
    let ai = bob.ai();
    let place = bob.papers_place().await?;
    for (name, content) in LETTERS {
        let given = if name.ends_with(".jpg") {
            Content::Image { media_type: "image/jpeg".into(), data: STANDARD.encode(content) }
        } else {
            let path = scratch.join(name);
            fs::write(&path, content)?;
            let file = bob.upload(&path, place.space, place.parent, |_| {}).await;
            fs::remove_file(&path)?;
            let file = file.with_context(|| format!("{name} could not be added"))?;
            Content::File { id: file.id, name: file.name }
        };
        let talk = ai.start(&NewConversation::default()).await?.id;
        ai.send(talk, &NewMessage { content: vec![given], ..NewMessage::default() }).await?;
        let paper = read(bob, talk).await.with_context(|| format!("{name} was not read"))?;
        // One of them is dealt with already.
        if name.starts_with("engineer") {
            let paper = bob.paper(paper).await?;
            let all: Vec<_> =
                paper.proposals.iter().map(|proposal| Accept { proposal: proposal.id, changed: None }).collect();
            bob.accept_proposals(paper.id, &all).await?;
        }
    }
    Ok(())
}

/// The letter in a conversation, once the assistant has said something about it.
async fn read(who: &Session, talk: Uuid) -> anyhow::Result<Uuid> {
    for _ in 0..300 {
        let details = who.ai().conversation(talk).await?;
        let paper = details.entries.iter().find_map(|entry| match &entry.body {
            EntryBody::Result { paper, .. } => *paper,
            _ => None,
        });
        if let Some(paper) = paper.filter(|_| details.conversation.state == ConversationState::Idle) {
            return Ok(paper);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    anyhow::bail!("the assistant took too long")
}

/// What the assistant reads because of a message: the file that came with it, or its picture.
pub fn given(message: &Value) -> Option<Value> {
    let content = &message["content"];
    let parts = content.as_array().map_or(&[][..], Vec::as_slice);
    // The hub writes a message without pictures as one text.
    let texts = content.as_str().into_iter().chain(parts.iter().filter_map(|part| part["text"].as_str()));
    let attached = texts.flat_map(str::lines).filter_map(|line| line.strip_prefix("[Attached: "));
    let files: Vec<&str> = attached.filter_map(|about| about.rsplit_once(", id ")?.1.strip_suffix(']')).collect();
    let pictures: Vec<usize> = (1..=parts.iter().filter(|part| part["type"] == "image_url").count()).collect();
    (!files.is_empty() || !pictures.is_empty()).then(|| json!({ "files": files, "pictures": pictures }))
}

/// What the assistant says next to the suggestions.
pub fn about(letter: &str) -> &'static str {
    match () {
        () if letter.contains("FibreNet") => {
            "The engineer comes on Thursday 18 February between 8 and 12. Someone over 18 has to be home."
        }
        () if letter.contains("fotball") => {
            "Emma's football starts again on Tuesday 12 January. The fee of 800 kr is due on 1 February."
        }
        () if letter.contains("Oliver") => {
            "Emma is invited to Oliver's party on Saturday 23 January. Sarah wants to know by the 16th if she can come."
        }
        () => "These are the dates and tasks I found in it.",
    }
}

/// The form that a model would fill in. The pretend one cannot see, so every picture is the same invitation to it.
pub fn sorted(letter: &str) -> Value {
    if letter.contains("fibrenet") {
        return json!({
            "title": "Engineer visit from FibreNet",
            "sender": "FibreNet",
            "summary": "An engineer comes on the morning of 18 February. Someone over 18 has to be at home.",
            "things": [{
                "kind": "event",
                "title": "FibreNet engineer",
                "day": { "weekday": "thursday", "day": 18, "month": 2 },
                "starts": "08:00",
                "ends": "12:00",
                "notes": "Someone over 18 must be home. Ref FN-20931",
                "icon": "🔧",
                "quote": "Your engineer visit is booked for Thu 18 Feb between 8am and 12pm.",
            }],
        });
    }
    if letter.contains("fotball") {
        return json!({
            "title": "Oppstart fotball",
            "sender": "Henrik Vik",
            "summary": "Fotballtreningen starter igjen i januar, og det er cup i Drammen i februar.",
            "things": [
                {
                    "kind": "event",
                    "title": "Fotballtrening",
                    "day": { "weekday": "tuesday", "day": 12, "month": 1 },
                    "starts": "17:00",
                    "ends": "18:30",
                    "every_weeks": 1,
                    "until": { "day": 16, "month": 3 },
                    "place": "Bakkenhallen",
                    "people": ["Emma"],
                    "icon": "⚽",
                    "quote": "Vi trener hver tirsdag kl. 17:00-18:30 i Bakkenhallen, fra og med 12. januar",
                },
                {
                    "kind": "event",
                    "title": "Fotballcup",
                    "day": { "day": 6, "month": 2 },
                    "last_day": { "day": 7, "month": 2 },
                    "place": "Drammen",
                    "people": ["Emma"],
                    "icon": "🏆",
                    "quote": "Helgen 6.-7. februar er det cup i Drammen.",
                },
                {
                    "kind": "reminder",
                    "title": "Betal treningsavgift",
                    "day": { "day": 1, "month": 2 },
                    "amount": { "value": "800", "currency": "NOK", "account": "1506 88 42104" },
                    "quote": "Treningsavgiften for våren er 800 kr og må være betalt innen 1. februar.",
                },
            ],
        });
    }
    if letter.contains("parents' evening") {
        return json!({
            "title": "Parents' evening for class 3B",
            "sender": "Nordvang School",
            "summary": "Ten minutes with Leo's teacher on 21 January. Pick a time by 12 January.",
            "things": [{
                "kind": "event",
                "title": "Parents' evening, Leo",
                "day": { "weekday": "thursday", "day": 21, "month": 1 },
                "starts": "18:20",
                "ends": "18:30",
                "place": "Nordvang School, room 12",
                "people": ["Leo"],
                "icon": "🏫",
                "quote": "Thursday 21 January between 17:00 and 20:00",
            }],
        });
    }
    if letter.contains("electricity invoice") {
        return json!({
            "title": "Electricity for December",
            "sender": "Nordlys Energy",
            "summary": "1,102 kWh for 1,284.00 kr, to pay by 14 January.",
            "organization": {
                "name": "Nordlys Energy",
                "about": "Our electricity",
                "phones": ["+47 00 00 05 40"],
                "email": "invoice@nordlys-energy.example",
                "hours": "Mon–Fri 08:00–16:00",
                "customer_number": "4471 208",
            },
            "things": [{
                "kind": "reminder",
                "title": "Pay 1,284 kr to Nordlys Energy",
                "day": { "day": 14, "month": 1 },
                "notes": "Account 1506 88 42104",
                "icon": "💡",
                "quote": "Due 14 January",
            }],
        });
    }
    json!({
        "text": "You're invited! Oliver is turning 9 and would love to celebrate with Emma!",
        "title": "Oliver's birthday party",
        "sender": "Sarah",
        "summary": "Oliver turns 9 and invites Emma to Jump Arena.",
        "things": [
            {
                "kind": "event",
                "title": "Oliver's birthday party",
                "day": { "weekday": "saturday", "day": 23, "month": 1 },
                "starts": "14:00",
                "ends": "16:30",
                "place": "Jump Arena, 14 Mill Road",
                "notes": "Bring grip socks. There will be cake!",
                "people": ["Emma"],
                "icon": "🎂",
                "quote": "Saturday 23 January 2 – 4:30 pm",
            },
            {
                "kind": "reminder",
                "title": "Tell Sarah if Emma can come",
                "day": { "day": 16, "month": 1 },
                "notes": "07700 900123",
                "people": ["Emma"],
                "quote": "Please let us know by the 16th if you can come.",
            },
        ],
    })
}
