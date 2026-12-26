//! Tasks that somebody has written down in their own words, and what the pretended AI makes of them. It looks after what
//! is new on the family calendar: one event gets a note, and another one needs an answer first. Every Sunday it helps with the
//! dinners of the week, because that is among the instructions of somebody.

use std::time::Duration;

use hub_client::{Session, protocol::ai::NewTask};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::{Value, json};

use crate::{calendar, pretend_ai::Say};

const WORDS: &str = "When something new is on the family calendar, note what we have to bring. Ask me before you sign us up for \
    anything that costs money.";

/// What one of the instructions is about, see [`crate::wiki`].
const DINNERS: &str = "help me plan the week's dinners";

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
    let id = after(question, "this is your task ").unwrap_or_default();
    let (says, input) = match () {
        () if words.contains("mail") => (
            "I'll check every new email from now on.",
            json!({
                "id": id,
                "title": "New mail",
                "instructions": "Keep answers short and friendly. Leave advertising alone.",
                "ask_first": words.contains("ask me"),
                "time": { "every_minutes": 2 },
                "only_when_changed": { "new": ["mail"] },
                "about": ["mail"]
            }),
        ),
        () if words.contains(DINNERS) => (
            "I'll suggest seven dinners every Sunday at 18:00.",
            json!({
                "id": id,
                "title": "Dinners for the week",
                "instructions": "Look at the calendar first. On busy days, suggest something quick.",
                "ask_first": false,
                "time": { "cron": "0 18 * * SUN" }
            }),
        ),
        () => (
            "I'll check every new event on the family calendar from now on and note what to bring. I'll ask before I \
             sign you up for anything.",
            json!({
                "id": id,
                "title": "What to bring",
                "instructions": "Write it into the notes of the event. Leave out what is always in the kids' bags.",
                "ask_first": false,
                "time": { "every_minutes": 2 },
                "only_when_changed": { "new": ["event"] },
                "about": ["event"]
            }),
        ),
    };
    if turn > 0 {
        return Say { text: says, ..Say::default() };
    }
    Say { thinking: "When does this task have to run?", calls: vec![("change_schedule", input)], ..Say::default() }
}

/// Which of somebody's instructions need a task.
pub fn which_need_one(question: &str) -> String {
    let needs = |line: &&str| line.contains(DINNERS);
    let number = |line: &str| Some(format!("{}: all", line.split_once(": ")?.0));
    question.lines().filter(needs).filter_map(number).collect::<Vec<_>>().join("\n")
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
    if question.contains(DINNERS) {
        let text = "Lentil soup on Monday, because Leo has judo until six. The other six days are in the list.";
        return Some(Say { text, ..Say::default() });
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
        calls.push(("hand_over", json!({ "things": things })));
    }
    Some(Say { calls, ..Say::default() })
}

/// The id that stands behind these words.
fn after<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    text.split_once(words)?.1.get(..36)
}
