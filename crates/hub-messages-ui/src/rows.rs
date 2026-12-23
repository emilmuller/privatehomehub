//! Turns a chat into the lines people see: who speaks for how long, days, and what happened in between. It draws
//! nothing, so it can be tested without a window.

use gpui_kit::SharedString;
use hub_chat_ui::days::day_name;
use hub_client::messenger::{Address, Body, CallEnd, ChatKind, ChatView, Delivery, Event, Message};
use jiff::{SignedDuration, ZonedDateTime, tz::TimeZone};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

/// Somebody who writes again within this time goes on with what they were saying.
pub const SAME_BREATH: SignedDuration = SignedDuration::from_mins(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// The chat begins here.
    Beginning,
    Day(SharedString),
    /// Everything below has not been seen yet.
    New,
    Happened(SharedString),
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
    pub note: Option<SharedString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writer {
    pub person: Option<Uuid>,
    pub name: String,
    pub is_ai: bool,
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
    let last_mine = messages.iter().rposition(|message| message.is_mine && is_said(message));
    for (index, message) in messages.iter().enumerate() {
        let date = message.at.to_zoned_datetime(zone.clone()).date();
        if day.replace(date) != Some(date) {
            rows.push(Row::Day(day_name(date, now.date()).into()));
        }
        let starts_new = new_after.is_some_and(|seen| message.number.is_some_and(|number| number > seen));
        if starts_new && !message.is_mine && !is_new && is_said(message) {
            is_new = true;
            rows.push(Row::New);
        }
        let event = match &message.body {
            Body::Event(event) => {
                rows.extend(words(event, message, chat).map(|words| Row::Happened(words.into())));
                continue;
            }
            _ => message,
        };
        let together = |other: Option<&Message>| {
            other.is_some_and(|other| {
                let (a, b) = (other.at.min(event.at), other.at.max(event.at));
                other.from == event.from
                    && is_said(other)
                    && is_same_day(a, b, zone)
                    && b.duration_since(a) < SAME_BREATH
            })
        };
        let opens = !together(index.checked_sub(1).and_then(|before| messages.get(before)))
            || matches!(rows.last(), Some(Row::New));
        let closes = !together(messages.get(index + 1));
        let delivery = match &message.body {
            Body::Text { delivery, .. } | Body::Location { delivery, .. } if message.is_mine => Some(*delivery),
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
            Some(word) => format!("{time} · {word}").into(),
            None => time.to_string().into(),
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

fn is_said(message: &Message) -> bool {
    !matches!(message.body, Body::Event(_))
}

pub fn is_same_day(a: jiff::Timestamp, b: jiff::Timestamp, zone: &TimeZone) -> bool {
    a.to_zoned_datetime(zone.clone()).date() == b.to_zoned_datetime(zone.clone()).date()
}

/// Says what happened to the chat.
fn words(event: &Event, message: &Message, chat: &ChatView) -> Option<String> {
    let me = chat.me().map(|me| me.address);
    let call =
        |who: &Address, name: &str| if Some(*who) == me { "you".to_owned() } else { first_name(name).to_owned() };
    let who = if message.is_mine { "You".to_owned() } else { first_name(&message.name).to_owned() };
    let is = |person: &str| if person == "you" { "are" } else { "is" };
    Some(match event {
        Event::Renamed { title } if title.is_empty() => format!("{who} took the name of this chat away"),
        Event::Renamed { title } => format!("{who} called this chat “{title}”"),
        Event::Added { who: added, name } => format!("{who} added {}", call(added, name)),
        Event::Removed { who: gone, name } => {
            let gone = call(gone, name);
            capital(&format!("{gone} {} not in this chat any more", is(&gone)))
        }
        Event::AiCame => format!("{who} let the AI in"),
        Event::AiWent => format!("{who} sent the AI away"),
        Event::NewKeys { who: changed, name } => {
            let person = call(changed, name);
            capital(&format!("{person} {} here with new keys, after choosing a new password", is(&person)))
        }
        Event::Unknown(_) => return None,
    })
}

fn capital(text: &str) -> String {
    hub_app::words::capital(text)
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// One line that stands for a message, for lists and quotes.
pub fn in_short(message: &Message) -> String {
    match &message.body {
        Body::Text { text, files, .. } if text.trim().is_empty() => match files.as_slice() {
            [file] if file.is_picture() => "📷 Photo".into(),
            [file] if file.is_video() => "🎬 Video".into(),
            [file] => format!("📎 {}", file.name),
            files if files.iter().all(|file| file.is_picture()) => format!("📷 {} photos", files.len()),
            files if files.iter().all(|file| file.is_picture() || file.is_video()) => {
                format!("📷 {} photos and videos", files.len())
            }
            files => format!("📎 {} files", files.len()),
        },
        Body::Text { text, .. } => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Body::Location { .. } => "📍 Live location".into(),
        Body::Call { .. } => call_in_words(message)
            .map(|(video, words)| format!("{} {words}", if video { "📹" } else { "📞" }))
            .unwrap_or_default(),
        Body::TakenBack => "Took a message back".into(),
        Body::Unreadable => "A message this app cannot read".into(),
        Body::Event(_) => String::new(),
    }
}

/// Whether a call that is over was one with video, and what it was like for whoever looks. `None` for something else
/// than a call.
pub fn call_in_words(message: &Message) -> Option<(bool, String)> {
    let Body::Call { video, end } = message.body else { return None };
    let kind = if video { "video call" } else { "call" };
    let words = match (end, message.is_mine) {
        (CallEnd::Talked { seconds }, _) => {
            let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
            let lasted = match (hours, minutes) {
                (0, 0) => format!("{seconds} s"),
                (0, _) if seconds > 0 && minutes < 10 => format!("{minutes} min {seconds} s"),
                (0, _) => format!("{minutes} min"),
                _ => format!("{hours} h {minutes} min"),
            };
            format!("{} · {lasted}", if video { "Video call" } else { "Call" })
        }
        (CallEnd::Missed, false) => format!("Missed {kind}"),
        (CallEnd::Missed, true) => "No answer".into(),
        (CallEnd::Declined, false) => format!("You said no to a {kind}"),
        (CallEnd::Declined, true) => format!("Your {kind} was declined"),
        (CallEnd::Failed, _) => format!("The {kind} did not get through"),
    };
    Some((video, words))
}

/// For answering without words.
pub const QUICK: [&str; 6] = ["❤️", "👍", "😂", "😮", "😢", "🙏"];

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
    use hub_client::messenger::{MemberRole, MemberView};

    use super::*;

    fn address(number: u128) -> Address {
        Address { home: hub_client::protocol::HubKey([7; 32]), account: Uuid::from_u128(number) }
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
            answer: None,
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
            identity: hub_client::protocol::chats::PublicIdentity { signing: vec![].into(), sealing: vec![].into() },
        };
        ChatView {
            id: Uuid::nil(),
            kind: ChatKind::Group,
            title: String::new(),
            emoji: String::new(),
            members: vec![member(1), member(0)],
            messages: messages.into(),
            growing: vec![],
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
