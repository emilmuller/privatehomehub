//! Tasks that somebody has written down in their own words, and what the pretended AI makes of them. It looks after what
//! is new on the family calendar: one event gets a note, and another one needs an answer first.

use std::time::Duration;

use hub_client::{Session, protocol::ai::NewTask};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::{Value, json};

use crate::{calendar, pretend_ai::Say};

const WORDS: &str = "When something new is on the family calendar, note what we have to bring. Ask me before you sign us up for \
    anything that costs money.";

pub async fn fill(owner: &Session) -> anyhow::Result<()> {
    let ai = owner.ai();
    let task = ai.add_task(&NewTask { words: WORDS.into(), ..NewTask::default() }).await?;
    let until = async |runs: usize| -> anyhow::Result<()> {
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let all = ai.schedules().await?;
            if all.iter().any(|one| one.id == task.id && one.is_ready && one.runs.len() >= runs) {
                break;
            }
        }
        Ok(())
    };
    until(1).await?;
    let day = ZonedDateTime::now().date() + 12.days();
    calendar::put(owner, "Family", day, "Class trip to the lake at 8:30").await?;
    calendar::put(owner, "Family", day, "Climbing course for beginners at 17:00").await?;
    until(3).await
}

/// Somebody has written it down or changed it. Everything here is in small letters.
pub fn set_up(question: &str, turn: usize) -> Say {
    let words = question.split_once('“').and_then(|(_, rest)| rest.split_once('”')).map_or("", |(words, _)| words);
    let is_about_mail = words.contains("mail");
    if turn > 0 {
        let text = match is_about_mail {
            true => "From now on I look at every new email.",
            false => {
                "From now on I look at everything new on the family calendar and note what to bring. I ask before I sign you \
                 up for anything."
            }
        };
        return Say { text, ..Say::default() };
    }
    let instructions = match is_about_mail {
        true => "Keep answers short and friendly. Leave advertising alone.",
        false => "Write it into the notes of the event. Leave out what is always in the kids' bags.",
    };
    let title = if is_about_mail { "New mail" } else { "What to bring" };
    let input = json!({
        "id": after(question, "this is your task ").unwrap_or_default(),
        "title": title,
        "instructions": instructions,
        "ask_first": is_about_mail && words.contains("ask me"),
        "time": { "every_minutes": 2 },
        "only_when_changed": { "new": [if is_about_mail { "mail" } else { "event" }] },
        "about": [if is_about_mail { "mail" } else { "event" }],
        "routine": true
    });
    Say {
        thinking: "I work out when I have to do something.",
        calls: vec![("change_schedule", input)],
        ..Say::default()
    }
}

/// One of the times that it does its work. None if this is about something else.
pub fn work(question: &str, turn: usize) -> Option<Say> {
    if question.contains("take care of this one thing") {
        return Some(match turn {
            0 => Say {
                calls: vec![(
                    "ask_person",
                    json!({
                        "question": "The climbing course costs 90 per child. Should I sign up both Emma and Leo?",
                        "choices": ["Both", "Only Emma", "Neither"]
                    }),
                )],
                ..Say::default()
            },
            _ => Say { text: "I noted the answer for the climbing course.", ..Say::default() },
        });
    }
    let trip = question.lines().find(|line| line.contains("): class trip"));
    let course = question.lines().find(|line| line.contains("): climbing course"));
    if trip.is_none() && course.is_none() {
        return None;
    }
    if turn > 0 {
        return Some(Say { text: "I noted what Leo needs for the class trip.", ..Say::default() });
    }
    let mut calls: Vec<(&'static str, Value)> = Vec::new();
    if let Some(event) = trip.and_then(|line| after(line, "new (event ")) {
        let sql = format!(
            "update events set notes = 'Bring rubber boots, lunch and a change of clothes' where id = '{event}'"
        );
        calls.push((
            "change_data",
            json!({ "database": "home", "summary": "Note what to bring on the class trip", "statements": [sql] }),
        ));
    }
    if let Some(course) = course {
        let things = [json!({ "title": "Climbing course", "what": course })];
        calls.push(("hand_over", json!({ "why": "It costs money, so they have to say yes.", "things": things })));
    }
    Some(Say { calls, ..Say::default() })
}

/// The id that stands behind these words.
fn after<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    text.split_once(words)?.1.get(..36)
}
