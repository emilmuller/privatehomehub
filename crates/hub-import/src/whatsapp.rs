//! Chats that people exported from WhatsApp, one file for each.
//!
//! The file is made for reading, not for programs: dates and words are in the language of the phone, iPhones and
//! Android phones write it differently, and nothing says who exported it. So this looks at the whole file to find out
//! what the dates mean, and recognises attachments by whether there is a file of that name.
//!
//! Another hub writes its messages the same way, and says more about them in a file of its own.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use hub_client::protocol::data::MessagesCopy;
use jiff::{
    ToSpan,
    civil::{Date, Time},
};
use regex::Regex;

use crate::{Bundle, Chat, Entry, Hints, Id, Line, Reader, Taken, Things};

pub struct WhatsApp;

pub const SERVICE: &str = "WhatsApp";

const DAY: &str = r"(\d{1,4})[./-] ?(\d{1,2})[./-] ?(\d{1,4})\.?";
/// Between the day and the time there is a comma, a space or a small word, such as `kl.`.
const TIME: &str = r"(?:,|\s\S{1,4})?\s+(\d{1,2})[:.](\d{2})(?:[:.](\d{2}))?(?:\s?([AaPp])\.?\s?[Mm]\.?)?";

/// `[24.12.2023, 18:05:33] Anna: Hello`
static IPHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^\[{DAY}{TIME}\] (.*)$")).expect("tested"));
/// `24.12.2023, 18:05 - Anna: Hello`
static ANDROID: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^{DAY}{TIME} - (.*)$")).expect("tested"));
/// `<attached: 00000012-PHOTO-2023-12-24-18-05-33.jpg>`
static ATTACHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*<[^<>:]{1,40}: ?([^<>]+)>").expect("tested"));
/// `IMG-20231224-WA0001.jpg (file attached)`
static WITH_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+\.\w{1,5}) \([^()]+\)$").expect("tested"));
/// `WhatsApp Chat with Anna`, in many languages.
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^.*whatsapp(?:[ -]?chat)?\s*(?:-|\u{2013}|with|med|mit|con|com|avec|met|kanssa|z|:)\s+(.+)$")
        .expect("tested")
});
static COPY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" ?\(\d+\)$").expect("tested"));

/// Marks that only say in which direction to write. WhatsApp puts one before everything it adds itself.
const LEFT_TO_RIGHT: char = '\u{200e}';

fn is_direction(c: char) -> bool {
    matches!(c, LEFT_TO_RIGHT | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

struct Raw<'a> {
    day: [u32; 3],
    time: Time,
    rest: &'a str,
    more: Vec<&'a str>,
}

impl Reader for WhatsApp {
    fn read(&self, bundle: &Bundle, hints: &Hints, taken: &mut Taken, things: &mut Things) {
        for (id, entry) in bundle.entries.iter().enumerate() {
            let name = entry.name().to_lowercase();
            if taken.has(id) || entry.ending() != "txt" || !(name == "_chat.txt" || name.contains("whatsapp")) {
                continue;
            }
            let Ok(text) = bundle.text(id) else {
                taken.take(id);
                things.trouble(entry, "It can't be read");
                continue;
            };
            // Whatever lies beside it came with it.
            let beside: HashMap<&str, Id> = bundle
                .entries
                .iter()
                .enumerate()
                .filter(|(_, other)| (&other.container, other.folder()) == (&entry.container, entry.folder()))
                .map(|(id, other)| (other.name(), id))
                .collect();
            let known = things.messages.get(&id).cloned();
            let title = known.as_ref().map_or_else(|| title(entry), |known| known.title.clone());
            let Some(mut chat) = read(&text, &title, &beside, hints) else {
                if name == "_chat.txt" {
                    taken.take(id);
                    things.trouble(entry, "This chat has a format that isn't supported yet");
                }
                continue;
            };
            taken.take(id);
            for file in chat.lines.iter().filter_map(|line| line.file) {
                taken.take(file);
            }
            if let Some(MessagesCopy { is_group, service, .. }) = known {
                (chat.is_group, chat.service) = (is_group, service);
            }
            things.chats.push(chat);
        }
    }
}

/// What the file says the chat is called: the other person or the group.
fn title(entry: &Entry) -> String {
    let own = entry.name().rsplit_once('.').map_or(entry.name(), |(stem, _)| stem);
    let around = entry.folder().rsplit('/').next().filter(|folder| !folder.is_empty()).unwrap_or(&entry.container);
    let name = if own == "_chat" { around } else { own };
    let name: String = name.chars().filter(|c| !is_direction(*c)).collect();
    let name = name.strip_suffix(".zip").unwrap_or(&name);
    let name = COPY.replace(name, "");
    TITLE.captures(&name).map_or_else(|| name.trim().to_owned(), |found| found[1].trim().to_owned())
}

fn read(text: &str, title: &str, beside: &HashMap<&str, Id>, hints: &Hints) -> Option<Chat> {
    // Phones put spaces that do not break before `PM`.
    let text = text.replace(['\u{202f}', '\u{a0}'], " ").replace("\r\n", "\n");
    let plain = |line: &'_ str| line.trim_start_matches(is_direction).to_owned();
    let lines: Vec<(bool, String)> =
        text.split('\n').map(|line| (line.starts_with(LEFT_TO_RIGHT), plain(line))).collect();
    // The rest of the file is written like its beginning, so that a chat quoted in a message stays one message.
    let pattern = lines
        .iter()
        .take(20)
        .find_map(|(_, line)| [&*IPHONE, &*ANDROID].into_iter().find(|pattern| pattern.is_match(line)))?;
    let mut raws: Vec<Raw<'_>> = Vec::new();
    for (_, line) in &lines {
        match pattern.captures(line).and_then(|found| start(&found)) {
            Some(raw) => raws.push(raw),
            None => {
                if let Some(last) = raws.last_mut() {
                    last.more.push(line);
                }
            }
        }
    }
    let order = order(&raws, hints)?;

    let mut people: Vec<String> = Vec::new();
    let mut read = Vec::new();
    for raw in raws {
        let at = day(raw.day, order)?.to_datetime(raw.time);
        let (who, said) = match raw.rest.split_once(": ").or_else(|| raw.rest.strip_suffix(':').map(|who| (who, ""))) {
            Some((who, said)) if is_name(who) => (Some(who), said),
            _ => (None, raw.rest),
        };
        let who = who.map(|who| who.chars().filter(|c| !is_direction(*c)).collect::<String>().trim().to_owned());
        read.push((at, who, message(said, &raw.more, beside)));
    }
    // An iPhone lets the group itself say who joined it.
    let is_group = {
        let speakers: HashSet<&String> = read.iter().filter_map(|(_, who, _)| who.as_ref()).collect();
        speakers.len() > 2 || !speakers.is_empty() && !speakers.iter().any(|who| **who == title)
    };
    let lines = read.into_iter().map(|(at, who, mut line)| {
        line.at = at;
        line.from =
            who.filter(|who| !(line.is_notice && (is_group && *who == title || line.is_only_text()))).map(|who| {
                people.iter().position(|known| *known == who).unwrap_or_else(|| {
                    people.push(who);
                    people.len() - 1
                })
            });
        line
    });
    let lines: Vec<Line> = lines.filter(|line| !line.text.is_empty() || line.file.is_some()).collect();
    if people.is_empty() {
        return None;
    }
    let me = me(&people, title, is_group, hints);
    Some(Chat { service: SERVICE.into(), title: title.to_owned(), is_group, people, me, lines })
}

/// The day and the time at the beginning of a message.
fn start<'a>(found: &regex::Captures<'a>) -> Option<Raw<'a>> {
    let number = |index: usize| found.get(index).and_then(|digits| digits.as_str().parse::<u32>().ok());
    let mut hour = number(4)?;
    match found.get(7).map(|half| half.as_str().to_lowercase()).as_deref() {
        Some("p") if hour < 12 => hour += 12,
        Some("a") if hour == 12 => hour = 0,
        _ => {}
    }
    let time = Time::new(hour as i8, number(5)? as i8, number(6).unwrap_or(0) as i8, 0).ok()?;
    Some(Raw { day: [number(1)?, number(2)?, number(3)?], time, rest: found.get(8)?.as_str(), more: Vec::new() })
}

/// What WhatsApp says itself can have a colon in it, such as a new name for the group.
fn is_name(who: &str) -> bool {
    who.chars().count() <= 60 && !who.contains(['"', '\u{201c}', '\u{201d}', '\u{ab}', '\u{bb}'])
}

fn message(said: &str, more: &[&str], beside: &HashMap<&str, Id>) -> Line {
    let is_notice = said.starts_with(LEFT_TO_RIGHT);
    let clean = |text: &str| text.chars().filter(|c| !is_direction(*c)).collect::<String>();
    // A remark at the end, such as `<This message was edited>`.
    let end = more.last().copied().filter(|last| !last.is_empty()).unwrap_or(said);
    let remark = end.rfind(LEFT_TO_RIGHT).map(|at| clean(&end[at..])).filter(|remark| {
        remark.starts_with('<') && remark.ends_with('>') && !remark.contains(':') && clean(end) != *remark
    });
    let mut first = clean(said).trim().to_owned();
    let mut line = Line { is_notice, ..Line::default() };
    let attached = ATTACHED.captures(&first).map(|found| (found[1].trim().to_owned(), found[0].to_owned()));
    if let Some((name, whole)) = attached.filter(|(name, _)| beside.contains_key(name.as_str()) || name.contains('.')) {
        line.file = beside.get(name.as_str()).copied();
        line.is_left_out = line.file.is_none();
        if line.file.is_some() {
            first = first.replace(&whole, "").trim().to_owned();
            // Documents also say their name and how many pages they have.
            let stem = name.split_once('-').map_or(name.as_str(), |(_, name)| name);
            if first.starts_with(stem) || is_notice && first.contains('\u{2022}') {
                first.clear();
            }
        }
    } else if let Some(name) = WITH_FILE.captures(&first).map(|found| found[1].to_owned())
        && (beside.contains_key(name.as_str()) || name.contains("-WA"))
    {
        line.file = beside.get(name.as_str()).copied();
        line.is_left_out = line.file.is_none();
        if line.file.is_some() {
            first.clear();
        }
    } else if more.iter().all(|line| line.trim().is_empty()) {
        // `<Media omitted>` and `image omitted`, whatever the language.
        let is_bracket = first.starts_with('<') && first.ends_with('>');
        line.is_left_out = is_bracket || is_notice && first.split_whitespace().count() <= 3;
    }
    let mut text = first;
    for more in more {
        text.push('\n');
        text.push_str(&clean(more));
    }
    if let Some(remark) = remark {
        text = text.trim_end().strip_suffix(&remark).map(str::to_owned).unwrap_or(text);
    }
    line.text = text.trim().to_owned();
    line
}

const ORDERS: [[usize; 3]; 3] = [[2, 1, 0], [2, 0, 1], [0, 1, 2]];

/// `order` says where the year, the month and the day are.
fn day(numbers: [u32; 3], order: [usize; 3]) -> Option<Date> {
    let [year, month, day] = order.map(|at| numbers[at]);
    let year = match year {
        0..100 => year + 2000,
        // WhatsApp began in 2009.
        2009..2100 => year,
        _ => return None,
    };
    Date::new(year as i16, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()
}

/// Finds out whether `03/04/24` is in March or in April. Only one way makes sense for all of them, or puts them in the
/// right order. If a chat is too short to tell, the way people here write dates decides.
fn order(raws: &[Raw<'_>], hints: &Hints) -> Option<[usize; 3]> {
    let tomorrow = hints.today.saturating_add(1.day());
    let possible = ORDERS.into_iter().filter_map(|order| {
        let mut days = Vec::with_capacity(raws.len());
        for raw in raws {
            days.push(day(raw.day, order).filter(|day| *day <= tomorrow)?);
        }
        let back = days.windows(2).filter(|pair| pair[1] < pair[0]).count();
        let is_usual = order == if hints.month_first { ORDERS[1] } else { ORDERS[0] };
        Some(((back, !is_usual), order))
    });
    possible.min_by_key(|(how_bad, _)| *how_bad).map(|(_, order)| order)
}

/// Who exported it. In a chat of two that is the one the chat is not called after.
fn me(people: &[String], title: &str, is_group: bool, hints: &Hints) -> Option<usize> {
    if !is_group {
        return people.iter().position(|who| who != title);
    }
    let same = |one: &str, other: &str| one.to_lowercase() == other.to_lowercase();
    let whole = people.iter().position(|who| hints.names.iter().any(|name| same(name, who)));
    // The first name alone is enough if nobody else has it.
    let first = |name: &str| name.split_whitespace().next().unwrap_or_default().to_lowercase();
    whole.or_else(|| {
        let mut alike = people.iter().enumerate().filter(|(_, who)| hints.names.iter().any(|n| first(n) == first(who)));
        alike.next().filter(|_| alike.next().is_none()).map(|(at, _)| at)
    })
}

impl Line {
    fn is_only_text(&self) -> bool {
        self.file.is_none() && !self.is_left_out
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn hints() -> Hints {
        Hints { names: vec!["Bob Miller".into()], today: date(2026, 12, 23), month_first: false }
    }

    fn texts(chat: &Chat) -> Vec<(Option<&str>, &str)> {
        chat.lines.iter().map(|line| (line.from.map(|who| chat.people[who].as_str()), line.text.as_str())).collect()
    }

    #[test]
    fn an_iphone_in_english() {
        let text = "\u{feff}[24/12/2023, 18:05:33] Anna: \u{200e}Messages and calls are end-to-end encrypted. Only people in this chat can read them.\r\n\
            [24/12/2023, 18:05:40] Anna: Merry Christmas!\r\nAnd a happy new year: soon\r\n\
            \u{200e}[24/12/2023, 18:06:01] Bob: \u{200e}<attached: 00000003-PHOTO-2023-12-24-18-06-01.jpg>\r\n\
            \u{200e}[24/12/2023, 18:07:01] Bob: \u{200e}image omitted\r\n\
            [24/12/2023, 18:08:01] Bob: Thanks \u{200e}<This message was edited>\r\n";
        let beside = HashMap::from([("00000003-PHOTO-2023-12-24-18-06-01.jpg", 7)]);
        let chat = read(text, "Anna", &beside, &hints()).unwrap();
        assert!(!chat.is_group);
        assert_eq!(chat.me.map(|me| chat.people[me].as_str()), Some("Bob"));
        assert_eq!(
            texts(&chat),
            [
                (None, "Messages and calls are end-to-end encrypted. Only people in this chat can read them."),
                (Some("Anna"), "Merry Christmas!\nAnd a happy new year: soon"),
                (Some("Bob"), ""),
                (Some("Bob"), "image omitted"),
                (Some("Bob"), "Thanks"),
            ]
        );
        assert_eq!((chat.lines[2].file, chat.lines[3].is_left_out), (Some(7), true));
        assert_eq!(chat.lines[1].at, date(2023, 12, 24).at(18, 5, 40, 0));
    }

    #[test]
    fn an_android_group_in_norwegian() {
        let text = "03.04.2024, 21:15 - Meldinger og samtaler er ende-til-ende-kryptert.\n\
            03.04.2024, 21:15 - Kari opprettet gruppen \"Hytta: 2024\"\n\
            03.04.2024, 21:16 - Kari: Hvem blir med?\n\
            04.04.2024, 08:01 - Ola Nordmann: IMG-20240404-WA0001.jpg (fil vedlagt)\nSe her\n\
            04.04.2024, 08:02 - Bob: <Media utelatt>\n\
            04.04.2024, 08:03 - Bob: Se p\u{e5} 12.04.2024, 10:00 - det passer\n";
        let beside = HashMap::from([("IMG-20240404-WA0001.jpg", 3)]);
        let chat = read(text, "Hytta: 2024", &beside, &hints()).unwrap();
        assert!(chat.is_group);
        assert_eq!(chat.people, ["Kari", "Ola Nordmann", "Bob"]);
        assert_eq!(chat.me, Some(2));
        assert_eq!(chat.lines[0].from, None);
        assert_eq!(chat.lines[1].text, "Kari opprettet gruppen \"Hytta: 2024\"");
        assert_eq!((chat.lines[3].file, chat.lines[3].text.as_str()), (Some(3), "Se her"));
        assert!(chat.lines[4].is_left_out);
        assert_eq!(chat.lines[5].text, "Se p\u{e5} 12.04.2024, 10:00 - det passer");
        assert_eq!(chat.lines[2].at, date(2024, 4, 3).at(21, 16, 0, 0));
    }

    #[test]
    fn dates_explain_each_other() {
        let first = |text: &str| read(text, "Anna", &HashMap::new(), &hints()).unwrap().lines[0].at;
        // Only one of them says that the month comes first.
        let us = "3/4/24, 9:15\u{202f}PM - Anna: Hi\n3/14/24, 12:01\u{202f}AM - Bob: Hi";
        assert_eq!(first(us), date(2024, 3, 4).at(21, 15, 0, 0));
        // Here only the order does: every other way would go back in time.
        let us = "1/2/24, 9:15 AM - Anna: Hi\n1/3/24, 9:15 AM - Bob: Hi\n2/1/24, 9:15 AM - Bob: Hi";
        assert_eq!(first(us), date(2024, 1, 2).at(9, 15, 0, 0));
        assert_eq!(first("[2024-03-04, 9:15:01 p.m.] Anna: Hi\n"), date(2024, 3, 4).at(21, 15, 1, 0));
        assert_eq!(first("24.12.23 kl. 18.05 - Anna: Hi\n"), date(2023, 12, 24).at(18, 5, 0, 0));
        assert_eq!(first("3/4/24, 09:15 - Anna: Hi\n"), date(2024, 4, 3).at(9, 15, 0, 0));
    }

    #[test]
    fn names_of_files_say_whose_chat_it_is() {
        let name = |name: &str| TITLE.captures(name).map(|found| found[1].to_owned());
        assert_eq!(name("WhatsApp Chat with Anna Lee").as_deref(), Some("Anna Lee"));
        assert_eq!(name("WhatsApp Chat - Anna").as_deref(), Some("Anna"));
        assert_eq!(name("WhatsApp-chat med Fam").as_deref(), Some("Fam"));
        assert_eq!(name("Chat de WhatsApp con Ana").as_deref(), Some("Ana"));
    }

    #[test]
    fn other_files_are_no_chats() {
        assert!(read("Dear diary,\ntoday: nothing", "Anna", &HashMap::new(), &hints()).is_none());
    }
}
