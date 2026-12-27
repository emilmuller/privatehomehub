//! Mail that comes once Bob's assistant handles it by itself, and what the pretend AI does about each one.

use std::time::Duration;

use anyhow::Context;
use hub_client::protocol::{
    ai::{Autonomy, ConversationState, handling::Outcome},
    wiki::Topic,
};
use hub_pretend_mail::PretendMail;
use jiff::{ToSpan, ZonedDateTime, civil::Date};
use serde_json::{Value, json};

use super::{ALICE, BOB, EMPTY, Letter, SCHOOL};
use crate::{family::Family, files, pretend_ai::Say};

const GARAGE: (&str, &str) = ("Lars at Fjord Garage", "lars@fjordgarage.example");
const PARCELS: (&str, &str) = ("Nordpost", "no-reply@nordpost.example");
const CLINIC: (&str, &str) = ("Fjord Clinic", "no-reply@fjordclinic.example");
const SOUPS: (&str, &str) = ("The Slow Kitchen", "hello@slowkitchen.example");

const TICKETS: &str = "Itinerary Lisbon.pdf";
/// Bob knows of it already, so the assistant marks it as read.
const PARCEL: &str = "Your parcel is ready for pickup";

/// How the pretend AI decides: the subject, what happens, why, and what it says if it only tells Bob.
const DECISIONS: &[(&str, &str, &str, &str, &str)] = &[
    ("Our flights to Lisbon", "work", "Has flights for your calendar", "", ""),
    ("Your car is ready", "work", "Needs to know when you pick it up", "", ""),
    ("New letter from Fjord Clinic", "work", "A letter to read for you", "", ""),
    (PARCEL, "nothing", "You don't want to be notified about parcels", "", ""),
    ("Twenty soups for January", "nothing", "Only recipes, nothing to do", "", ""),
    (
        "Forest trip on Thursday",
        "tell",
        "Leo has to bring something on Thursday",
        "Leo's class goes to the forest on Thursday",
        "He needs rubber boots, a packed lunch and something to sit on.",
    ),
];

const LETTERS: &[Letter] = &[
    Letter {
        talk: "january-soups",
        from: SOUPS,
        to: &[BOB],
        subject: "Twenty soups for January",
        at: (0, 0, 58),
        text: "One for every weekday, and most of them take half an hour. The recipes are on our page.",
        is_news: true,
        is_new: true,
        ..EMPTY
    },
    Letter {
        talk: "pickup",
        from: PARCELS,
        to: &[BOB],
        subject: PARCEL,
        at: (0, 0, 41),
        text: "Your parcel 3730 4419 2210 is waiting for you at Extra Skogveien. Bring your ID, and pick it up within \
               seven days.",
        is_new: true,
        ..EMPTY
    },
    Letter {
        talk: "forest",
        from: SCHOOL,
        to: &[BOB, ALICE],
        subject: "Forest trip on Thursday",
        at: (0, 0, 26),
        text: "Dear parents of class 3B,\n\nOn Thursday we spend the day in the forest. Please send your child with \
               rubber boots, a packed lunch and something to sit on.\n\nKind regards,\nIngrid Moe",
        is_new: true,
        ..EMPTY
    },
    Letter {
        talk: "garage",
        from: GARAGE,
        to: &[BOB],
        subject: "Your car is ready",
        at: (0, 0, 12),
        text: "Hi Bob,\n\nThe brakes are done and the car is ready. We are open until 17:00 today and from 8:00 on \
               Monday. When will you pick it up? Then I'll have it in front of the door.\n\nLars",
        is_new: true,
        ..EMPTY
    },
    Letter {
        talk: "clinic",
        from: CLINIC,
        to: &[BOB],
        subject: "New letter from Fjord Clinic",
        at: (0, 0, 8),
        text: "Hello Bob,\n\nYou have received a new letter. Log in to Fjord Clinic to read it.\n\nYou can't reply to \
               this email.",
        is_new: true,
        ..EMPTY
    },
    Letter {
        talk: "flights",
        from: ALICE,
        to: &[BOB],
        subject: "Our flights to Lisbon",
        at: (0, 0, 4),
        text: "Booked! The tickets are attached.\n\nAlice",
        is_new: true,
        ..EMPTY
    },
];

/// The assistant takes over, somebody writes down what they want, and then mail comes.
pub async fn fill(family: &Family, post: &PretendMail, samples: &std::path::Path) -> anyhow::Result<()> {
    let bob = &family.bob;
    let mailboxes = bob.mailboxes().await?;
    let mailbox = mailboxes.first().context("Bob has no mailbox")?;
    let topic = Topic::mail_account(mailbox.id);
    bob.ai().choose_level(topic.clone(), Some(Autonomy::WorksFreely)).await?;
    let now = ZonedDateTime::now();
    let tickets: &'static [u8] = Box::leak(tickets(now.date()).into_boxed_slice());
    for (index, letter) in LETTERS.iter().enumerate() {
        let came = now.saturating_sub(i64::from(letter.at.2).minutes());
        let file = (letter.talk == "flights").then_some((TICKETS, "application/pdf", tickets));
        let letter = Letter { file, ..*letter };
        post.put(BOB.1, "INBOX", &letter.raw(index, &came, samples)?, &[], came.timestamp()).context("no inbox")?;
    }
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let all = bob.ai().handling(&topic).await?.handled;
        let is_done = |one: &hub_client::protocol::ai::handling::Handled| match (one.outcome, &one.run) {
            (Outcome::Work, Some(run)) => run.state != ConversationState::Working,
            (Outcome::Work, None) | (Outcome::Waiting, _) => false,
            _ => true,
        };
        if all.len() >= LETTERS.len() && all.iter().all(is_done) {
            return Ok(());
        }
    }
    anyhow::bail!("the pretend AI did not handle the new mail")
}

/// The family is there from a Thursday to a Tuesday, which is in their calendar already.
fn days(today: Date) -> (Date, Date) {
    let monday = today - i32::from(today.weekday().to_monday_zero_offset()).days();
    (monday + (7 * 9 + 3).days(), monday + (7 * 10 + 1).days())
}

fn tickets(today: Date) -> Vec<u8> {
    let (there, back) = days(today);
    files::pdf(&[
        "Your trip to Lisbon",
        "Booking QK7PZT, 2 adults and 2 children",
        "",
        &format!("{}: Nordfly NF 1874", there.strftime("%A, %-d %B %Y")),
        "Oslo OSL 07:35 to Lisbon LIS 11:05",
        "",
        &format!("{}: Nordfly NF 1875", back.strftime("%A, %-d %B %Y")),
        "Lisbon LIS 17:10 to Oslo OSL 22:25",
        "",
        "Hand luggage: one bag of up to 8 kg for each person",
    ])
}

/// What happens with everything that came in. The question is in small letters.
pub fn decided(question: &str) -> Value {
    let all = question.split("<arrived number=\"").skip(1).map(|part| {
        let number: usize = part.split('"').next().and_then(|number| number.parse().ok()).unwrap_or_default();
        let known =
            DECISIONS.iter().find(|(subject, ..)| part.contains(&format!("title: {}\n", subject.to_lowercase())));
        match known {
            Some((subject, what, why, title, text)) => {
                let is_dealt_with = *subject == PARCEL;
                json!({
                    "number": number, "what": what, "why": why, "title": title, "text": text, "mark_read": is_dealt_with
                })
            }
            None => json!({ "number": number, "what": "nothing", "why": "The pretend AI doesn't know this email" }),
        }
    });
    json!({ "all": all.collect::<Vec<_>>() })
}

/// The work on one of them.
pub fn work(question: &str, turn: usize) -> Say {
    if question.contains("title: your car is ready") {
        return match turn {
            0 => Say {
                calls: vec![(
                    "ask_person",
                    json!({
                        "question": "Your car is ready at Fjord Garage. When should I tell Lars that you pick it up?",
                        "choices": ["Today before 17:00", "Monday at 8:00"]
                    }),
                )],
                ..Say::default()
            },
            _ => Say { text: "I'll write that to Lars and save it as a draft.", ..Say::default() },
        };
    }
    // Such as `itinerary lisbon.pdf (application/pdf, id 0198…/0)`.
    let file = question.split_once("application/pdf, id ").and_then(|(_, rest)| rest.split_once(')'));
    let Some((file, _)) = file else {
        return Say { text: "There was nothing to do.", ..Say::default() };
    };
    let mail = question.split_once("its own is ").and_then(|(_, rest)| rest.split_once('.')).unwrap_or_default().0;
    let (there, back) = days(ZonedDateTime::now().date());
    let flight = |title: &str, start: String, end: String, zones: &str, location: &str| {
        let input = json!({
            "calendar": "Personal", "title": title, "start": start, "end": end, "time_zone": zones, "location": location,
            "notes": "Booking QK7PZT", "attachments": [file]
        });
        ("save_event", input)
    };
    match turn {
        0 => Say {
            thinking: "The tickets are in the PDF. I have to know the days and times.",
            calls: vec![("open", json!({ "what": [file] }))],
            ..Say::default()
        },
        1 => Say {
            thinking: "Both flights are missing from the calendar. The times are local ones.",
            calls: vec![
                flight(
                    "Flight NF 1874 to Lisbon",
                    format!("{there}T07:35"),
                    format!("{there}T12:05"),
                    "Europe/Oslo",
                    "Oslo Airport",
                ),
                flight(
                    "Flight NF 1875 to Oslo",
                    format!("{back}T17:10"),
                    format!("{back}T21:25"),
                    "Europe/Lisbon",
                    "Lisbon Airport",
                ),
            ],
            ..Say::default()
        },
        2 => Say {
            calls: vec![
                // All of it is in the calendar and in his files, so there is nothing left to read.
                ("change_mail", json!({ "ids": [mail], "what": "mark_read" })),
                (
                    "notify",
                    json!({
                        "title": "Your flights to Lisbon are in your calendar",
                        "text": format!(
                            "Alice sent the tickets. You leave on {} at 07:35 and are back on {} at 22:25. The PDF is \
                             in your files and attached to both flights.",
                            there.strftime("%A, %-d %B"),
                            back.strftime("%A")
                        )
                    }),
                ),
            ],
            ..Say::default()
        },
        _ => Say {
            text: "I added both flights to your calendar, saved the tickets in your files and attached them.",
            ..Say::default()
        },
    }
}
