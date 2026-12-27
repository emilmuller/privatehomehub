//! The lines of a chat: who speaks for how long, days, and what happened in between.

use hub_messenger::{
    Address, AiMark, AiModels, Attachment, Body, CallEnd, ChatKind, ChatView, Delivery, Event, Kept, Message, Quote,
};
use hub_protocol::HubKey;
use hub_words::{Region, and, capital, day_name, length};
use hub_written::in_words;
use jiff::{SignedDuration, Timestamp, ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use super::{Whose, Writer, called, first_name, label, others};
use crate::conversation::made::name_of;

/// Somebody who writes again within this time goes on with what they were saying.
pub const SAME_BREATH: SignedDuration = SignedDuration::from_mins(5);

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
    pub time: String,
    /// The time, and how far one's own message has come. Only where nobody goes on for a while, so that a chat isn't full
    /// of times.
    pub note: Option<String>,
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
pub fn rows(
    chat: &ChatView,
    writers: Vec<Writer>,
    new_after: Option<i64>,
    now: &ZonedDateTime,
    region: &Region,
) -> Vec<Row> {
    let zone = now.time_zone();
    let time = |message: &Message| region.time(zone.to_datetime(message.at).time());
    let mut rows = vec![Row::Beginning];
    let mut day = None;
    let mut is_new = false;
    let messages: Vec<&Message> = chat.messages.iter().chain(&chat.growing).collect();
    let last_mine = messages.iter().rposition(|message| message.is_mine && is_said(message));
    // Nobody says that a call is over. In a group, it stands between what people say.
    let is_aside = |message: &Message| chat.kind == ChatKind::Group && matches!(message.body, Body::Call { .. });
    for (index, &message) in messages.iter().enumerate() {
        let date = message.at.to_zoned_datetime(zone.clone()).date();
        if day.replace(date) != Some(date) {
            rows.push(Row::Day(day_name(date, now.date())));
        }
        let starts_new = new_after.is_some_and(|seen| message.number.is_some_and(|number| number > seen));
        if starts_new && !message.is_mine && !is_new && is_said(message) {
            is_new = true;
            rows.push(Row::New);
        }
        let event = match &message.body {
            Body::Event(event) => {
                rows.extend(words(event, message, chat).map(Row::Happened));
                continue;
            }
            Body::AiModels { models, by } => {
                let by = models
                    .by
                    .and_then(|who| chat.member(who))
                    .filter(|who| who.is_me)
                    .map_or(by.as_deref(), |_| Some("You"));
                rows.push(Row::Happened(other_models(models, by, message, chat)));
                continue;
            }
            _ if is_aside(message) => {
                let time = time(message);
                rows.extend(call_in_words(message).map(|(_, words)| Row::Happened(format!("{words} · {time}"))));
                continue;
            }
            _ => message,
        };
        let together = |other: Option<&Message>| {
            other.is_some_and(|other| {
                let (a, b) = (other.at.min(event.at), other.at.max(event.at));
                other.from == event.from
                    && is_said(other)
                    && !is_aside(other)
                    && is_same_day(a, b, zone)
                    && b.duration_since(a) < SAME_BREATH
            })
        };
        let opens = !together(index.checked_sub(1).and_then(|before| messages.get(before)).copied())
            || matches!(rows.last(), Some(Row::New));
        let closes = !together(messages.get(index + 1).copied());
        let delivery = match &message.body {
            Body::Text { delivery, .. } | Body::Location { delivery, .. } if message.is_mine => Some(*delivery),
            _ => None,
        };
        // Only the newest one says how far it has come, unless something is wrong with an earlier one.
        let word = match delivery {
            Some(Delivery::Failed) => Some("Not sent"),
            Some(Delivery::OnItsWay) if chat.waits_for.is_some() || chat.locked.is_some() => Some("Pending"),
            Some(Delivery::OnItsWay) => Some("Sending"),
            Some(Delivery::Sent) if Some(index) == last_mine => Some("Sent"),
            Some(Delivery::Read) if Some(index) == last_mine => Some("Seen"),
            _ => None,
        };
        let goes_on = messages.get(index + 1).is_some_and(|next| {
            is_said(next) && is_same_day(message.at, next.at, zone) && next.at.duration_since(message.at) < SAME_BREATH
        });
        let time = time(message);
        let note = match word {
            Some(word) if closes || matches!(delivery, Some(Delivery::Failed)) => Some(format!("{time} · {word}")),
            _ => (closes && !goes_on).then(|| time.clone()),
        };
        // What the AI says has its own line for that, with the model.
        let note = note.filter(|_| !message.is_ai);
        rows.push(Row::Said(Box::new(Said {
            message: message.clone(),
            opens,
            closes,
            is_named: opens && !message.is_mine && (chat.kind == ChatKind::Group || message.is_ai),
            time,
            note,
        })));
    }
    // What it writes is there to be seen already.
    let writers: Vec<Writer> = writers.into_iter().filter(|writer| !writer.is_ai || chat.growing.is_empty()).collect();
    if !writers.is_empty() {
        rows.push(Row::Writing(writers));
    }
    rows
}

fn is_said(message: &Message) -> bool {
    !matches!(message.body, Body::Event(_) | Body::AiModels { .. })
}

pub fn is_same_day(a: Timestamp, b: Timestamp, zone: &TimeZone) -> bool {
    a.to_zoned_datetime(zone.clone()).date() == b.to_zoned_datetime(zone.clone()).date()
}

/// Says what happened to the chat.
fn words(event: &Event, message: &Message, chat: &ChatView) -> Option<String> {
    let me = chat.me().map(|me| me.address);
    let call =
        |who: &Address, name: &str| if Some(*who) == me { "you".to_owned() } else { first_name(name).to_owned() };
    let who = if message.is_mine { "You".to_owned() } else { first_name(&message.name).to_owned() };
    let is = |person: &str| if person == "you" { "are" } else { "is" };
    let my_home = me.map(|me| me.home);
    let assistant = |ai: Option<&AiMark>| {
        let home = ai.filter(|ai| Some(ai.address.home) != my_home).map(|ai| ai.home.as_str());
        called(ai.map_or("", |ai| &ai.name), Whose::new(home, chat))
    };
    let assistant_of = |home: &HubKey, name: &str| match Some(*home) == my_home {
        true => called("", Whose::Mine),
        false => called("", Whose::Of(name)),
    };
    Some(match event {
        Event::Renamed { title } if title.is_empty() => format!("{who} removed the chat name"),
        Event::Renamed { title } => format!("{who} named this chat “{title}”"),
        Event::PictureChanged => format!("{who} changed the group picture"),
        Event::PictureRemoved => format!("{who} removed the group picture"),
        Event::Added { who: added, name } => format!("{who} added {}", call(added, name)),
        Event::Removed { who: gone, name } => {
            let gone = call(gone, name);
            capital(&format!("{gone} {} no longer in this chat", is(&gone)))
        }
        // Of a chat at home everybody knows what that means.
        Event::AiCame { ai, .. } if chat.homes.len() < 2 => format!("{who} added {}", assistant(ai.as_ref())),
        Event::AiCame { ai, asked } => {
            let ai = assistant(ai.as_ref());
            format!("{who} {} {ai}. It can read new messages from now on", if *asked { "allowed" } else { "added" })
        }
        Event::AiWent { ai, left: true } => {
            capital(&format!("{} left with the last member of its home", assistant(ai.as_ref())))
        }
        Event::AiWent { ai, .. } => format!("{who} removed {}", assistant(ai.as_ref())),
        Event::AiAsked { home, name } => format!("{who} asked to add {}", assistant_of(home, name)),
        Event::AiDeclined { home, name, withdrawn: true } => {
            format!("{who} withdrew the request to add {}", assistant_of(home, name))
        }
        Event::AiDeclined { home, name, .. } => format!("{who} didn't allow {}", assistant_of(home, name)),
        Event::LinkCreated => format!("{who} created a meeting link"),
        Event::LinkTurnedOff => format!("{who} turned off the meeting link"),
        Event::NewKeys { who: changed, name } => {
            let person = call(changed, name);
            capital(&format!("{person} {} using a new safety number after a password reset", is(&person)))
        }
        Event::NotAllowed { .. } => {
            format!("{who} changed this chat without permission. It's restored automatically when an admin is online")
        }
        Event::Unknown(_) => return None,
    })
}

/// Says that an assistant uses other models now, and who reads what is written here because of that.
fn other_models(models: &AiModels, by: Option<&str>, message: &Message, chat: &ChatView) -> String {
    let assistant = called(&message.name, Whose::new(message.home.as_deref(), chat));
    match by {
        Some(who) => format!("{} switched {assistant} to {}", first_name(who), name_of(&models.model)),
        None => match and(&models.sends_to) {
            Some(outside) => capital(&format!("{assistant} now sends messages to {outside}")),
            None => capital(&format!("{assistant} now runs locally and no longer sends messages to an AI service")),
        },
    }
}

/// Over a message, and before it in a list.
pub fn writer_of(message: &Message) -> String {
    match message.is_ai {
        true => label(&message.name, message.home.as_deref()),
        false => first_name(&message.name).to_owned(),
    }
}

/// The last thing somebody said, with who it was.
pub fn last_words(chat: &ChatView) -> Option<String> {
    let last = chat.messages.iter().rfind(|message| is_said(message))?;
    let words = in_short(last);
    // A call belongs to everybody who was in it.
    if matches!(last.body, Body::Call { .. }) {
        return Some(words);
    }
    Some(speaker(last, chat).map_or_else(|| words.clone(), |speaker| format!("{speaker}: {words}")))
}

/// Who said something, for a line about it. In a chat of two it can only be the other one, and that is its name.
pub fn speaker(message: &Message, chat: &ChatView) -> Option<String> {
    match others(chat).count() {
        _ if message.is_mine => Some("You".into()),
        0 | 1 if !message.is_ai => None,
        _ => Some(writer_of(message)),
    }
}

/// One line that stands for a message, for lists and quotes.
pub fn in_short(message: &Message) -> String {
    match &message.body {
        Body::Text { text, files, unknown, .. } if text.trim().is_empty() => match files_in_short(files) {
            Some((sign, words)) => format!("{sign} {words}"),
            None => in_words(unknown.first().map_or("", String::as_str)),
        },
        Body::Text { text, poll: Some(_), .. } => format!("📊 {}", in_words(text)),
        Body::Text { text, .. } => in_words(text),
        Body::Location { .. } => "📍 Live location".into(),
        Body::Call { .. } => call_in_words(message).map(|(_, words)| words).unwrap_or_default(),
        Body::TakenBack => "Deleted message".into(),
        Body::Unreadable => "Unreadable message".into(),
        Body::Unknown => "Unsupported message".into(),
        Body::Event(_) | Body::AiModels { .. } => String::new(),
    }
}

/// What files somebody sent, with a sign for them.
fn files_in_short(files: &[Attachment]) -> Option<(&'static str, String)> {
    Some(match files {
        [] => return None,
        [file] if file.is_picture() => ("📷", "Photo".into()),
        [file] if file.is_video() => ("🎬", "Video".into()),
        [file] if file.is_voice() => match file.seconds {
            Some(seconds) => ("🎤", format!("Voice message ({})", length(seconds as f32))),
            None => ("🎤", "Voice message".into()),
        },
        [file] => ("📎", file.name.clone()),
        files if files.iter().all(|file| file.is_picture()) => ("📷", format!("{} photos", files.len())),
        files if files.iter().all(|file| file.is_picture() || file.is_video()) => {
            ("📷", format!("{} photos and videos", files.len()))
        }
        files => ("📎", format!("{} files", files.len())),
    })
}

/// What a screen reader says before the text of a message. Everybody else sees by the side that it is on who wrote it, and
/// what it has besides the text. `writer` is `None` for one's own.
pub fn said_before(writer: Option<&str>, answers: Option<&Quote>, files: &[Attachment], is_poll: bool) -> String {
    let writer = writer.unwrap_or("You");
    let mut words = match answers {
        Some(quote) => format!("{writer}, replying to {}:", first_name(&quote.name)),
        None => format!("{writer}:"),
    };
    let what = files_in_short(files).map(|(_, what)| what).or(is_poll.then(|| "Poll".into()));
    if let Some(what) = what {
        words += &format!(" {what}.");
    }
    words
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
        (CallEnd::Declined, false) => format!("Declined {kind}"),
        (CallEnd::Declined, true) => format!("{} declined", capital(kind)),
        (CallEnd::Failed, _) => format!("{} failed", capital(kind)),
    };
    Some((video, words))
}

/// What several AIs keep in the same words is there once.
pub fn same_memos(kept: &[Kept]) -> Vec<Vec<&Kept>> {
    let mut all: Vec<Vec<&Kept>> = Vec::new();
    for memo in kept {
        match all.iter_mut().find(|same| same[0].text == memo.text) {
            Some(same) => same.push(memo),
            None => all.push(vec![memo]),
        }
    }
    all
}

/// For answering without words.
pub const QUICK: [&str; 6] = ["❤️", "👍", "😂", "😮", "😢", "🙏"];

pub fn find(rows: &[Row], message: Uuid) -> Option<usize> {
    rows.iter().position(|row| row.message().is_some_and(|other| other.id == message))
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::AiChoice;

    use super::*;
    use crate::chat::tests::{address, chat, message, text};

    fn in_words(rows: &[Row]) -> Vec<String> {
        let words = rows.iter().map(|row| match row {
            Row::Beginning => "beginning".into(),
            Row::Day(day) => format!("— {day}"),
            Row::New => "new".into(),
            Row::Happened(words) => words.clone(),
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
        let writers = vec![Writer { person: None, name: "Alice".into(), home: None, is_ai: false }];
        assert_eq!(
            in_words(&rows(&chat, writers, Some(6), &now, &Region::from_locale("nb-NO"))),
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
    fn a_screen_reader_says_who_wrote_what() {
        let quote = Quote { message: Uuid::nil(), name: "Bob Berg".into(), text: "Coffee?".into() };
        assert_eq!(said_before(Some("Alice"), None, &[], false), "Alice:");
        assert_eq!(said_before(None, Some(&quote), &[], false), "You, replying to Bob:");
        assert_eq!(said_before(Some("Alice"), None, &[], true), "Alice: Poll.");
    }

    #[test]
    fn times_stand_where_a_chat_pauses() {
        let now = "2026-12-22T21:40[Europe/Oslo]".parse().unwrap();
        let chat = chat(vec![
            message(1, 1, "22T08:00", text("Milk?")),
            message(2, 0, "22T08:01", text("Got it")),
            message(3, 1, "22T08:02", text("Thanks")),
            message(4, 1, "22T09:30", text("And bread")),
        ]);
        assert_eq!(
            in_words(&rows(&chat, Vec::new(), None, &now, &Region::from_locale("nb-NO")))[2..],
            [
                "named alone Milk?",
                // How far one's own message has come is always there.
                "alone (08:01 · Seen) Got it",
                "named alone (08:02) Thanks",
                "named alone (09:30) And bread",
            ]
        );
    }

    #[test]
    fn everybody_sees_who_switched_the_assistant_and_who_reads_along() {
        let now = "2026-12-22T21:40[Europe/Oslo]".parse().unwrap();
        let (opus, qwen) = (
            AiChoice { name: "Opus".into(), provider: "Claude".into(), ..AiChoice::default() },
            AiChoice { name: "Qwen".into(), at_home: true, ..AiChoice::default() },
        );
        let says = |number, model: &AiChoice, sends_to: &[&str], by: Option<(Address, &str)>| {
            let sends_to = sends_to.iter().map(ToString::to_string).collect();
            let by_whom = by.map(|(_, name)| name.to_owned());
            let models = AiModels {
                model: model.clone(),
                sends_to,
                by: by.map(|(who, _)| who),
                text: "The same in words".into(),
            };
            let body = Body::AiModels { models, by: by_whom };
            Message { is_ai: true, name: "Assistant".into(), ..message(number, 1, "22T08:00", body) }
        };
        let chat = chat(vec![
            says(1, &opus, &["Claude"], Some((address(1), "Alice Berg"))),
            says(2, &qwen, &[], Some((address(0), "Bob Berg"))),
            says(3, &opus, &["Claude", "OpenAI"], None),
            says(4, &qwen, &[], None),
        ]);
        assert_eq!(
            in_words(&rows(&chat, Vec::new(), None, &now, &Region::from_locale("nb-NO")))[2..],
            [
                "Alice switched the assistant to Opus (Claude, cloud)",
                "You switched the assistant to Qwen (local)",
                "The assistant now sends messages to Claude and OpenAI",
                "The assistant now runs locally and no longer sends messages to an AI service",
            ]
        );
        assert_eq!(last_words(&chat), None);
    }
}
