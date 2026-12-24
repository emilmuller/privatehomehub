//! What came in the mail, and what the pretend AI makes of it.

use std::{fs, path::Path, time::Duration};

use anyhow::Context;
use hub_client::protocol::papers::{Accept, PaperState};
use serde_json::{Value, json};

use crate::family::Family;

/// The made-up letters that measure how well a model reads.
macro_rules! letter {
    ($name:literal) => {
        ($name, include_bytes!(concat!("../../hub-papers/letters/made/", $name)))
    };
}
const LETTERS: &[(&str, &[u8])] =
    &[letter!("engineer-visit.txt"), letter!("football-season.eml"), letter!("birthday-party.jpg")];

pub async fn hand_in(family: &Family, scratch: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(scratch)?;
    let bob = &family.bob;
    let place = bob.papers_place().await?;
    for (name, content) in LETTERS {
        let path = scratch.join(name);
        fs::write(&path, content)?;
        let file = bob.upload(&path, place.space, place.parent, |_| {}).await;
        fs::remove_file(&path)?;
        let mut paper = bob.hand_in(&[file.with_context(|| format!("{name} could not be added"))?.id]).await?;
        for _ in 0..200 {
            if paper.state != PaperState::Reading {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            paper = bob.paper(paper.id).await?;
        }
        // One of them is dealt with already.
        if name.starts_with("engineer") {
            let all: Vec<_> =
                paper.proposals.iter().map(|proposal| Accept { proposal: proposal.id, changed: None }).collect();
            bob.accept_proposals(paper.id, &all).await?;
        }
    }
    Ok(())
}

/// The form that a model would fill in. The pretend one cannot see, so every picture is the same invitation to it.
pub fn sorted(letter: &str) -> Value {
    if letter.contains("fibrenet") {
        return json!({
            "title": "Engineer visit from FibreNet",
            "sender": "FibreNet",
            "summary": "An engineer comes on the morning of 18 February. Somebody over 18 has to be at home.",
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
