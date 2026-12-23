//! Turns a chat into the lines people see: who speaks for how long, days, and what happened in between. It draws
//! nothing, so it can be tested without a window.

use std::{collections::HashMap, time::Instant};

use hub_protocol::chats::Writing;
use jiff::{SignedDuration, ToSpan, ZonedDateTime, civil::Date};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::{
    state::{ChatKind, MemberRole},
    view::{Body, ChatView, Delivery, MemberView, Message},
    words::what_happened,
};

/// Somebody who writes again within this time goes on with what they were saying.
const SAME_BREATH: SignedDuration = SignedDuration::from_mins(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// The chat begins here.
    Beginning,
    Day(String),
    /// Everything below has not been seen yet.
    New,
    Happened(String),
    Said(Box<Said>),
    Writing(Vec<Writer>),
}

/// One message, and where it stands among those around it.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub message: Message,
    /// The first and the last of several by the same person.
    pub opens: bool,
    pub closes: bool,
    /// Whether it says who wrote it. In a chat of two everybody knows.
    pub is_named: bool,
    /// The time, and how far one's own message has come. Under the last one only.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writer {
    pub person: Option<Uuid>,
    pub name: String,
    pub is_ai: bool,
}

impl Message {
    /// False for what only happened to the chat.
    pub fn is_said(&self) -> bool {
        !matches!(self.body, Body::Event(_))
    }

    /// Whether the same person said `next` in the same breath.
    pub fn goes_on_with(&self, next: &Self) -> bool {
        let between = next.at.duration_since(self.at);
        self.from == next.from && self.is_said() && next.is_said() && between.abs() < SAME_BREATH
    }
}

/// Who is writing in a chat at this moment, without the person who looks.
pub fn writers(chat: &ChatView, writing: &HashMap<Writing, Instant>) -> Vec<Writer> {
    let now = Instant::now();
    let accounts = writing.iter().filter(|(writing, until)| writing.chat == chat.id && **until > now);
    let accounts: Vec<Uuid> = accounts.map(|(writing, _)| writing.account).collect();
    let members = chat.members.iter().filter(|member| !member.is_me && accounts.contains(&member.address.account));
    let writer = |member: &MemberView| Writer {
        person: member.person,
        name: member.name.clone(),
        is_ai: member.role == MemberRole::Ai,
    };
    members.map(writer).collect()
}

impl Row {
    /// What stays the same when the words of a row change.
    pub fn is_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Said(a), Self::Said(b)) => a.message.id == b.message.id,
            (Self::Writing(_), Self::Writing(_)) => true,
            _ => self == other,
        }
    }

    pub fn message(&self) -> Option<&Message> {
        match self {
            Self::Said(said) => Some(&said.message),
            _ => None,
        }
    }
}

/// `new_after` is the number of the last letter that had been seen when the chat was opened.
pub fn rows(chat: &ChatView, writers: Vec<Writer>, new_after: Option<i64>, now: &ZonedDateTime) -> Vec<Row> {
    let zone = now.time_zone();
    let mut rows = vec![Row::Beginning];
    let mut day = None;
    let mut is_new = false;
    let messages = &chat.messages;
    let last_mine = messages.iter().rposition(|message| message.is_mine && message.is_said());
    for (index, message) in messages.iter().enumerate() {
        let date = message.at.to_zoned_datetime(zone.clone()).date();
        if day.replace(date) != Some(date) {
            rows.push(Row::Day(day_name(date, now.date())));
        }
        let starts_new = new_after.is_some_and(|seen| message.number.is_some_and(|number| number > seen));
        if starts_new && !message.is_mine && !is_new && message.is_said() {
            is_new = true;
            rows.push(Row::New);
        }
        if let Body::Event(event) = &message.body {
            rows.extend(what_happened(event, message, chat).map(Row::Happened));
            continue;
        }
        let day_of = |message: &Message| message.at.to_zoned_datetime(zone.clone()).date();
        let together = |a: &Message, b: &Message| a.goes_on_with(b) && day_of(a) == day_of(b);
        let before = index.checked_sub(1).and_then(|before| messages.get(before));
        let opens = !before.is_some_and(|before| together(before, message)) || matches!(rows.last(), Some(Row::New));
        let closes = !messages.get(index + 1).is_some_and(|after| together(message, after));
        let delivery = match &message.body {
            Body::Text { delivery, .. } if message.is_mine => Some(*delivery),
            _ => None,
        };
        // Only the newest one says how far it has come, unless something is wrong with an earlier one.
        let word = match delivery {
            Some(Delivery::Failed) => Some("Not sent"),
            Some(Delivery::OnItsWay) => Some("Sending"),
            Some(Delivery::Sent) if Some(index) == last_mine => Some("Sent"),
            Some(Delivery::Read) if Some(index) == last_mine => Some("Seen"),
            _ => None,
        };
        let time = message.at.to_zoned_datetime(zone.clone()).strftime("%H:%M");
        let note = (closes || matches!(delivery, Some(Delivery::Failed))).then(|| match word {
            Some(word) => format!("{time} · {word}"),
            None => time.to_string(),
        });
        rows.push(Row::Said(Box::new(Said {
            message: message.clone(),
            opens,
            closes,
            is_named: opens && !message.is_mine && (chat.kind == ChatKind::Group || message.is_ai),
            note,
        })));
    }
    if !writers.is_empty() {
        rows.push(Row::Writing(writers));
    }
    rows
}

fn day_name(day: Date, today: Date) -> String {
    if day == today {
        "Today".into()
    } else if day == today.saturating_sub(1.day()) {
        "Yesterday".into()
    } else if day < today && day > today.saturating_sub(7.days()) {
        day.strftime("%A").to_string()
    } else if day.year() == today.year() {
        day.strftime("%A %-d %B").to_string()
    } else {
        day.strftime("%-d %B %Y").to_string()
    }
}

/// When something was, as short as it can be, for lists.
pub fn short_time(at: jiff::Timestamp, now: &ZonedDateTime) -> String {
    let then = at.to_zoned_datetime(now.time_zone().clone());
    let (day, today) = (then.date(), now.date());
    if day == today {
        then.strftime("%H:%M").to_string()
    } else if day == today.saturating_sub(1.day()) {
        "Yesterday".into()
    } else if day > today.saturating_sub(7.days()) {
        day.strftime("%A").to_string()
    } else if day.year() == today.year() {
        day.strftime("%-d %b").to_string()
    } else {
        day.strftime("%-d %b %Y").to_string()
    }
}

/// One to three emoji and nothing else are shown large.
pub fn is_only_emoji(text: &str) -> bool {
    let mut count = 0;
    let all = text.trim().graphemes(true).filter(|part| !part.trim().is_empty()).all(|part| {
        count += 1;
        emojis::get(part).is_some()
    });
    all && (1..=3).contains(&count)
}

/// The addresses of web pages in a text, as ranges of bytes.
pub fn links(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut start = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        let inner = word.trim_start_matches(['(', '<', '"', '“']);
        let skipped = word.len() - inner.len();
        let inner = inner.trim_end_matches(['.', ',', ')', '!', '?', ':', ';', '>', '"', '”']);
        let rest = inner.strip_prefix("https://").or_else(|| inner.strip_prefix("http://"));
        if rest.is_some_and(|rest| !rest.is_empty()) {
            found.push(start + skipped..start + skipped + inner.len());
        }
        start += part.len();
    }
    found
}

pub fn find(rows: &[Row], message: Uuid) -> Option<usize> {
    rows.iter().position(|row| row.message().is_some_and(|other| other.id == message))
}

#[cfg(test)]
mod tests {
    use crate::{Address, Event, words::in_short};

    use super::*;

    fn address(number: u128) -> Address {
        Address { home: hub_protocol::HubKey([7; 32]), account: Uuid::from_u128(number) }
    }

    fn message(number: i64, from: u128, at: &str, body: Body) -> Message {
        Message {
            id: Uuid::from_u128(number as u128),
            number: Some(number),
            at: format!("2026-12-{at}[Europe/Oslo]").parse::<ZonedDateTime>().unwrap().timestamp(),
            from: address(from),
            person: None,
            name: ["Bob Berg", "Alice Berg"][from as usize].into(),
            is_mine: from == 0,
            is_ai: false,
            body,
        }
    }

    fn text(words: &str) -> Body {
        Body::Text {
            text: words.into(),
            edited: false,
            answers: None,
            files: vec![],
            reactions: vec![],
            delivery: Delivery::Read,
        }
    }

    fn chat(messages: Vec<Message>) -> ChatView {
        let member = |number| MemberView {
            address: address(number),
            person: None,
            name: String::new(),
            role: MemberRole::Admin,
            is_me: number == 0,
            read: 0,
            identity: hub_protocol::chats::PublicIdentity { signing: vec![].into(), sealing: vec![].into() },
        };
        ChatView {
            id: Uuid::nil(),
            kind: ChatKind::Group,
            title: String::new(),
            emoji: String::new(),
            members: vec![member(1), member(0)],
            messages: messages.into(),
            unread: 0,
            read: 0,
            gone: false,
            at: jiff::Timestamp::UNIX_EPOCH,
        }
    }

    fn in_words(rows: &[Row]) -> Vec<String> {
        let words = rows.iter().map(|row| match row {
            Row::Beginning => "beginning".into(),
            Row::Day(day) => format!("— {day}"),
            Row::New => "new".into(),
            Row::Happened(words) => words.to_string(),
            Row::Said(said) => format!(
                "{}{}{} {}",
                if said.is_named { "named " } else { "" },
                match (said.opens, said.closes) {
                    (true, true) => "alone",
                    (true, false) => "first",
                    (false, true) => "last",
                    (false, false) => "middle",
                },
                said.note.as_ref().map(|note| format!(" ({note})")).unwrap_or_default(),
                in_short(&said.message)
            ),
            Row::Writing(writers) => format!("{} writes", writers[0].name),
        });
        words.collect()
    }

    #[test]
    fn messages_stand_together_when_they_belong_together() {
        let now = "2026-12-22T21:40[Europe/Oslo]".parse().unwrap();
        let chat = chat(vec![
            message(1, 1, "21T23:58", text("Good")),
            message(2, 1, "21T23:59", text("night")),
            message(3, 1, "22T00:01", text("Awake?")),
            message(4, 0, "22T08:00", text("Morning")),
            message(5, 0, "22T08:20", Body::Event(Event::Added { who: address(1), name: "Alice Berg".into() })),
            message(6, 1, "22T08:21", text("Hi")),
            message(7, 1, "22T08:22", text("all")),
        ]);
        let writers = vec![Writer { person: None, name: "Alice".into(), is_ai: false }];
        assert_eq!(
            in_words(&rows(&chat, writers, Some(6), &now)),
            [
                "beginning",
                "— Yesterday",
                "named first Good",
                "last (23:59) night",
                "— Today",
                "named alone (00:01) Awake?",
                "alone (08:00 · Seen) Morning",
                "You added Alice",
                "named first Hi",
                "new",
                "named alone (08:22) all",
                "Alice writes",
            ]
        );
    }

    #[test]
    fn a_few_emoji_are_shown_large() {
        assert!(is_only_emoji("❤️"));
        assert!(is_only_emoji(" 👨‍👩‍👧 🎉"));
        assert!(!is_only_emoji("🎉🎉🎉🎉"));
        assert!(!is_only_emoji("ok 👍"));
        assert!(!is_only_emoji(""));
        assert!(!is_only_emoji("5"));
    }

    #[test]
    fn links_are_found_without_what_is_around_them() {
        let text = "Look (https://example.com/a?b=c), or http://x.no. Not https:// though";
        let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["https://example.com/a?b=c", "http://x.no"]);
    }
}
