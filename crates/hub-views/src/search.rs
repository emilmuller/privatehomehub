//! What the hub has found, and what somebody can look for alone.

use std::{collections::HashSet, iter, ops::Range};

use hub_protocol::{
    calendar::{EventDraft, Meaning},
    search::Found,
};
use hub_words::Region;
use jiff::{
    Timestamp, ZonedDateTime,
    civil::{Date, DateTime, Time},
};
use uuid::Uuid;

use crate::{
    called::Typed,
    kinds::{kind_in_words, places_in_words},
};

/// Something to look for alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filter {
    pub name: &'static str,
    /// What the hub calls it. Nothing for everything.
    pub kinds: &'static [&'static str],
    /// The page that finds it by itself, because the hub cannot read it.
    pub page: Option<&'static str>,
}

impl Filter {
    const fn of(name: &'static str, kinds: &'static [&'static str]) -> Self {
        Self { name, kinds, page: None }
    }

    /// For a question to the hub.
    pub fn kinds(&self) -> Vec<String> {
        self.kinds.iter().map(|kind| kind.to_string()).collect()
    }
}

const ALL: Filter = Filter::of("All", &[]);
const FILES: Filter = Filter::of("Files", &["file", "folder", "paper"]);
const PHOTOS: Filter = Filter::of("Photos", &["photo", "video", "picture", "album"]);
const MESSAGES: Filter = Filter { page: Some("messages"), ..Filter::of("Messages", &[]) };
const EMAIL: Filter = Filter::of("Email", &["mail"]);
const EVENTS: Filter = Filter::of("Events", &["event"]);
const PEOPLE: Filter = Filter::of("People", &["person", "organization"]);
const WIKI: Filter = Filter::of("Wiki", &["wiki", "memo"]);

/// For a search of everything.
pub const FILTERS: [Filter; 10] = [
    ALL,
    FILES,
    PHOTOS,
    MESSAGES,
    EMAIL,
    EVENTS,
    PEOPLE,
    WIKI,
    Filter::of("Posts", &["post", "note"]),
    Filter::of("Assistant", &["conversation", "scheduled_task", "skill", "instructions"]),
];

/// What a page of the wiki can be based on.
pub const SOURCES: [Filter; 7] = [ALL, FILES, PHOTOS, EMAIL, EVENTS, PEOPLE, Filter::of("Memories", &["memo"])];

/// What the hub found, in the order to show it, with how good each is. `by_name` is the same for the words with the names of
/// those who are only called “mum” in them, and `people` are the best of them alone. Whoever types
/// the name of one looks for them first, and then for what else has that name in it. With more words, such as “rose phone
/// number”, only what has all of them comes before the person.
pub fn in_order<'a>(
    finds: &'a [Found],
    by_name: &'a [Found],
    people: &'a [Found],
    typed: &Typed,
) -> Vec<(f32, &'a Found)> {
    // What is written about somebody can be in several places, for whoever may see it, and each of them finds them.
    let mut known = HashSet::new();
    let mut is_new = |found: &&'a Found| known.insert((found.source.as_str(), found.id));
    let named = people.iter().filter(|person| typed.has_first_name(&person.title));
    let people: Vec<&Found> = named.filter(&mut is_new).collect();
    let mut by_name = by_name.iter().peekable();
    let mut both = Vec::new();
    for found in finds {
        both.extend(iter::from_fn(|| by_name.next_if(|other| other.score >= found.score)));
        both.push(found);
    }
    let mut all: Vec<(f32, &Found)> =
        both.into_iter().chain(by_name).filter(is_new).map(|found| (found.score, found)).collect();
    let good = if people.iter().any(|person| typed.found_in(&person.title).is_some()) { 1. } else { NAMED };
    let at = all.iter().position(|(score, _)| *score <= good).unwrap_or(all.len());
    all.splice(at..at, people.into_iter().map(|person| (good, person)));
    all
}

/// How good a person is whose name is only a part of what somebody typed.
const NAMED: f32 = 0.85;

/// What can be attached to something. A search of everything finds the rest.
pub const ATTACHABLE: [Filter; 7] = [ALL, FILES, PHOTOS, EMAIL, WIKI, EVENTS, PEOPLE];

/// Something that the hub found, as one line of a list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub title: String,
    /// Where it is and when it was.
    pub note: String,
    /// The words around what was found, if they say more than the title.
    pub text: String,
    /// Where the words that somebody typed are in the text.
    pub marks: Vec<Range<usize>>,
    /// The photo to show for it.
    pub picture: Option<Uuid>,
}

impl Line {
    pub fn of(found: &Found, now: &ZonedDateTime, region: &Region) -> Self {
        let title = if found.title.is_empty() { &found.text } else { &found.title };
        let mut note: Vec<String> = found.page.map(|page| format!("Page {page}")).into_iter().collect();
        // Where it is tells what it is. Without that, an album could pass for the event with the same name.
        let places: Vec<_> = places_in_words(&found.kind, &found.within).collect();
        note.push(match found.kind.as_str() {
            "mail" if !found.within.is_empty() => sender(&found.within).to_owned(),
            kind if places.is_empty() => kind_in_words(kind),
            _ => places.join(", "),
        });
        note.extend(when(found, now, region));
        let picture = matches!(found.kind.as_str(), "photo" | "video" | "picture").then_some(found.id);
        let mut line = Self { title: title.clone(), note: note.join(" · "), picture, ..Self::default() };
        // The words are often only the title once more.
        let is_worth_it = !found.text.is_empty() && (found.source != "home" || says_more(found));
        if *title != found.text && is_worth_it {
            let (text, marks) = match found.source.as_str() {
                "home" => noted(&found.text, &found.marks, region),
                _ => (found.text.clone(), found.marks.clone()),
            };
            (line.text, line.marks) = plain(&text, &marks);
        }
        line
    }
}

/// Who wrote a mail, without their address if there is a name too. That one stands in the mail.
fn sender(within: &str) -> &str {
    within.split_once(" <").map_or(within, |(name, _)| name)
}

/// Whether somebody looks for a word that stands neither in the title nor in the place. Nobody reads what a database says
/// about something for any other reason.
fn says_more(found: &Found) -> bool {
    let shown = format!("{} {}", found.title, found.within).to_lowercase();
    let word = |(from, to): &(u32, u32)| found.text.get(*from as usize..*to as usize);
    found.marks.iter().filter_map(word).any(|word| !shown.contains(&word.to_lowercase()))
}

/// What the database says about something, for people: only what has a word that somebody looks for, and `Location: Oslo`
/// for `location: Oslo`. What says itself what it is does without the name of its column.
fn noted(text: &str, marks: &[(u32, u32)], region: &Region) -> (String, Vec<(u32, u32)>) {
    const BETWEEN: &str = " · ";
    const CLEAR: [&str; 4] = ["kind", "what", "type", "state"];
    let (mut shown, mut moved) = (String::new(), Vec::new());
    let mut start = 0;
    for part in text.split(BETWEEN) {
        let inside = |(from, to): &&(u32, u32)| *from as usize >= start && *to as usize <= start + part.len();
        let marked: Vec<_> = marks.iter().filter(inside).collect();
        if !marked.is_empty() {
            let is_name = |name: &str| {
                name.starts_with(char::is_lowercase)
                    && name.chars().all(|letter| letter.is_alphabetic() || letter == ' ')
            };
            let name = part.split_once(": ").map(|(name, _)| name).filter(|name| is_name(name)).unwrap_or_default();
            // Where the value begins, before and now.
            let old = if name.is_empty() { 0 } else { name.len() + 2 };
            if !shown.is_empty() {
                shown.push_str(BETWEEN);
            }
            if !name.is_empty() && !CLEAR.contains(&name) {
                shown.extend([&*kind_in_words(name), ": "]);
            }
            let to = shown.len();
            let value = &part[old..];
            let said = in_words(value, region);
            let values = marked.iter().filter(|(from, _)| *from as usize >= start + old);
            moved.extend(values.filter_map(|(from, end)| {
                let place = *from as usize - start - old..*end as usize - start - old;
                // In other words, such as the year of a day, it is somewhere else.
                let from = if said == value { place.start } else { said.find(value.get(place.clone())?)? };
                Some(((to + from) as u32, (to + from + place.len()) as u32))
            }));
            shown.push_str(&said);
        }
        start += part.len() + BETWEEN.len();
    }
    (shown, moved)
}

/// A value of the database as its reader is used to it. The hub writes days and times the way computers read them, because it
/// doesn't know who will read them.
pub fn in_words(value: &str, region: &Region) -> String {
    if let Ok(day) = Date::strptime("%Y-%m-%d", value) {
        return day.strftime("%-d %B %Y").to_string();
    }
    match DateTime::strptime("%Y-%m-%d %H:%M", value) {
        // Whole days begin at midnight.
        Ok(time) if time.time() == Time::midnight() => in_words(&time.date().to_string(), region),
        Ok(time) => region.exactly(time),
        Err(_) if matches!(value, "yes" | "no") => kind_in_words(value),
        Err(_) => value.to_owned(),
    }
}

/// The text without the signs of Markdown, and where the marks are in it then.
pub fn plain(text: &str, marks: &[(u32, u32)]) -> (String, Vec<Range<usize>>) {
    let mut plain = String::with_capacity(text.len());
    // Where each byte of the text has gone.
    let mut places = Vec::with_capacity(text.len() + 1);
    let mut rest = text.chars().peekable();
    while let Some(letter) = rest.next() {
        places.extend(std::iter::repeat_n(plain.len(), letter.len_utf8()));
        let is_after_space = plain.is_empty() || plain.ends_with(' ');
        // A dash between two spaces is one of a list, because the text is on one line.
        let is_sign = matches!(letter, '*' | '#' | '`' | '|')
            || is_after_space && (letter == ' ' || letter == '-' && rest.peek() == Some(&' '));
        if !is_sign {
            plain.push(letter);
        }
    }
    places.push(plain.len());
    let moved = |(from, to): &(u32, u32)| {
        let range = *places.get(*from as usize)?..*places.get(*to as usize)?;
        (!range.is_empty()).then_some(range)
    };
    let marks = marks.iter().filter_map(moved).collect();
    (plain, marks)
}

/// When it is, or when somebody wrote or changed it last.
pub fn when(found: &Found, now: &ZonedDateTime, region: &Region) -> Option<String> {
    // What the database keeps can be a day that is still to come, such as the one that a task is due.
    let is_planned = found.kind == "event" || found.source == "home";
    found.at.map(|at| if is_planned { on(at, now, region) } else { region.ago(at, now) })
}

/// Such as `Fri 14 Feb 2027, 18:00`. The year is only there if it is another one, and the time if there is one.
fn on(at: Timestamp, now: &ZonedDateTime, region: &Region) -> String {
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let day = at.strftime(if at.year() == now.year() { "%a %-d %b" } else { "%a %-d %b %Y" });
    if at.time() == Time::midnight() { day.to_string() } else { format!("{day}, {}", region.time(at.time())) }
}

/// Whether somebody typed the address of a page on the web, and whether it cannot be anything else.
pub fn is_address(typed: &str) -> Option<bool> {
    if typed.contains(char::is_whitespace) || typed.contains('@') {
        return None;
    }
    if let Some((scheme, rest)) = typed.split_once("://") {
        return (matches!(scheme.to_lowercase().as_str(), "http" | "https") && !rest.is_empty()).then_some(true);
    }
    let (host, path) = typed.split_once('/').map_or((typed, None), |(host, path)| (host, Some(path)));
    let (name, end) = host.rsplit_once('.')?;
    let is_host = !name.is_empty() && end.chars().count() >= 2 && end.chars().all(char::is_alphabetic);
    is_host.then_some(path.is_some() || host.starts_with("www."))
}

/// Whether somebody says that they look for a photo: "photos of leo", "video from the cabin".
pub fn names_photos(words: &str) -> bool {
    const PHOTOS: [&str; 7] = ["photo", "foto", "picture", "image", "bild", "video", "selfie"];
    let words = words.to_lowercase();
    words.split_whitespace().any(|word| PHOTOS.iter().any(|photo| word.starts_with(photo)))
}

/// Whether somebody asks something, also without a question mark. The words are those of the languages that the hub reads
/// dates in, because only there "What's on on Friday" could pass for something to add.
pub(crate) fn is_question(words: &str) -> bool {
    const BEGIN: [&str; 27] = [
        "what", "when", "where", "who", "why", "how", "which", "is", "are", "do", "does", "did", "find", "search",
        "hva", "når", "hvor", "hvem", "hvorfor", "hvordan", "hvilken", "hvilke", "hvilket", "er", "har", "finn", "søk",
    ];
    let first: String = words.trim().chars().take_while(|letter| letter.is_alphabetic()).collect();
    words.ends_with(['?', '？', '؟']) || BEGIN.contains(&first.to_lowercase().as_str())
}

/// Whether somebody said when it is. `draft` is what the hub understood, which always has some time.
pub fn says_when(draft: &EventDraft) -> bool {
    draft.words.iter().any(|part| matches!(part.meaning, Meaning::When | Meaning::Repeat))
}

/// Whether somebody more likely wants to add what they typed than to find it: it says when, and that is still to come.
/// `draft` is what the hub understood of it.
pub fn is_to_add(words: &str, draft: &EventDraft, today: Date) -> bool {
    let is_to_come = draft.repeat.is_some() || draft.when.start().date() >= today;
    says_when(draft) && is_to_come && !draft.title.is_empty() && !is_question(words) && !names_photos(words)
}

/// Whether this is a question or something to do, and not a few words to look for. It goes by the form alone, so that it
/// works in every language.
pub fn is_said_to_somebody(words: &str) -> bool {
    const SENTENCE: usize = 4;
    words.ends_with(['?', '？', '؟']) || words.split_whitespace().count() >= SENTENCE
}

/// The words around the first mark, for where there is no room for all of the text.
pub fn around(text: &str, marks: &[Range<usize>], most: usize) -> (String, Vec<Range<usize>>) {
    /// So many letters stand before the mark.
    const BEFORE: usize = 14;
    let first = marks.first().map_or(0, |mark| mark.start);
    let mut start = text[..first].char_indices().rev().nth(BEFORE).map_or(0, |(at, _)| at);
    if start > 0 {
        // Begins with a whole word.
        start = text[start..first].find(' ').map_or(first, |space| start + space + 1);
    }
    let end = text[start..].char_indices().nth(most).map_or(text.len(), |(at, _)| start + at);
    let front = if start > 0 { "…" } else { "" };
    let shown = text[start..end].trim_end();
    let back = if end < text.len() { "…" } else { "" };
    let inside = marks.iter().filter(|mark| mark.start >= start && mark.end <= start + shown.len());
    let moved = inside.map(|mark| mark.start - start + front.len()..mark.end - start + front.len());
    (format!("{front}{shown}{back}"), moved.collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_the_database_says_is_shown_for_words_that_are_nowhere_else() {
        let text = "calendar: Kids location: the Sports Hall attends Leo Berg";
        let says_more = |word: &str| {
            let from = text.find(word).unwrap() as u32;
            let found = json!({
                "source": "home", "id": Uuid::nil(), "kind": "event", "title": "Judo with leo", "within": "Kids",
                "text": text, "marks": [[from, from + word.len() as u32]], "score": 1.0,
            });
            super::says_more(&serde_json::from_value(found).unwrap())
        };
        assert!(says_more("Sports"));
        assert!(!says_more("Leo") && !says_more("Kids"));
    }

    #[test]
    fn what_the_database_says_is_written_for_people() {
        let text =
            "kind: sensor · what: humidity · their name: Bath 2 · room: Bathroom · attends Leo Berg · 18:30: judo";
        let noted = |word: &str| {
            let from = text.find(word).unwrap() as u32;
            let (shown, marks) = super::noted(text, &[(from, from + word.len() as u32)], &Region::from_locale("nb-NO"));
            let marked: Vec<_> = marks.iter().map(|(from, to)| &shown[*from as usize..*to as usize]).collect();
            assert!(marked == [word] || marked.is_empty(), "{marked:?}");
            shown
        };
        assert_eq!(noted("humidity"), "humidity");
        assert_eq!(noted("Bath 2"), "Their name: Bath 2");
        assert_eq!(noted("Leo"), "attends Leo Berg");
        assert_eq!(noted("judo"), "18:30: judo");
        // Somebody typed the name of the column.
        assert_eq!(noted("room"), "Room: Bathroom");
    }

    #[test]
    fn days_and_times_of_the_database_are_written_for_whoever_reads_them() {
        let text = "due: 2027-01-03 · starts: 2027-01-06 14:15 · ends: 2027-01-18 00:00 · paid: yes";
        let noted = |word: &str, locale: &str| {
            let all = text.match_indices(word).map(|(at, _)| (at as u32, (at + word.len()) as u32));
            let (shown, marks) = super::noted(text, &all.collect::<Vec<_>>(), &Region::from_locale(locale));
            let marked =
                marks.iter().map(|(from, to)| shown[*from as usize..*to as usize].to_owned()).collect::<Vec<_>>();
            (shown, marked.join(" "))
        };
        let (shown, marked) = noted("2027", "nb-NO");
        assert_eq!(shown, "Due: 3 January 2027 · Starts: 6 January 2027, 14:15 · Ends: 18 January 2027");
        assert_eq!(marked, "2027 2027 2027");
        assert!(noted("2027", "en-US").0.contains("6 January 2027, 2:15"), "{}", noted("2027", "en-US").0);
        assert_eq!(noted("yes", "nb-NO"), ("Paid: Yes".into(), String::new()));
        for (value, words) in [("12", "12"), ("2026-12-25 and later", "2026-12-25 and later")] {
            assert_eq!(in_words(value, &Region::from_locale("nb-NO")), words);
        }
    }

    #[test]
    fn a_day_that_something_is_due_is_only_a_day() {
        let now: ZonedDateTime = "2026-12-27T10:00[Europe/Oslo]".parse().unwrap();
        let when = |source: &str, at: &str| {
            let at = at.parse::<ZonedDateTime>().unwrap().timestamp();
            let found = json!({
                "source": source, "id": Uuid::nil(), "kind": "to_dos", "title": "Paint", "at": at, "score": 1.0,
            });
            super::when(&serde_json::from_value(found).unwrap(), &now, &Region::from_locale("nb-NO")).unwrap()
        };
        assert_eq!(when("home", "2026-12-26T00:00[Europe/Oslo]"), "Sat 26 Dec");
        assert_eq!(when("home", "2027-01-12T00:00[Europe/Oslo]"), "Tue 12 Jan 2027");
        assert_eq!(when("home", "2026-12-28T09:00[Europe/Oslo]"), "Mon 28 Dec, 09:00");
        assert_eq!(when("files", "2026-12-26T09:00[Europe/Oslo]"), "yesterday at 09:00");
    }

    #[test]
    fn a_person_comes_first_when_somebody_types_their_name() {
        let found = |kind: &str, title: &str, score: f32| {
            let id = Uuid::from_u128(title.len() as u128);
            let found = json!({ "source": "home", "id": id, "kind": kind, "title": title, "score": score });
            serde_json::from_value::<Found>(found).unwrap()
        };
        let rose = found("person", "Rose Hill", 0.5);
        // The hub finds them where everyone can see them, and once more in what only some can.
        let twice = [rose.clone(), rose.clone()];
        let finds = [found("event", "Dinner with Rose", 0.95), found("album", "Roses", 0.8), rose.clone(), rose];
        let order = |typed: &str| {
            let all = in_order(&finds, &[], &twice, &Typed::new(typed));
            all.iter().map(|(_, found)| found.title.as_str()).collect::<Vec<_>>().join(", ")
        };
        for typed in ["rose", "Rose Hill"] {
            assert_eq!(order(typed), "Rose Hill, Dinner with Rose, Roses", "{typed}");
        }
        assert_eq!(order("dinner with rose"), "Dinner with Rose, Rose Hill, Roses");
        assert_eq!(order("roses"), "Dinner with Rose, Roses, Rose Hill");
        // Somebody typed “mum's birthday”.
        let by_name = [found("event", "Rose's birthday", 0.9), finds[1].clone()];
        let all = in_order(&finds, &by_name, &twice, &Typed::new("Rose birthday"));
        let all: Vec<_> = all.iter().map(|(_, found)| found.title.as_str()).collect();
        assert_eq!(all, ["Dinner with Rose", "Rose's birthday", "Rose Hill", "Roses"]);
    }

    #[test]
    fn the_signs_of_markdown_are_left_out() {
        let text = "… - To fill up the **boiler**, open the tap - *Blåser* # Ås";
        let at = |word: &str| text.find(word).map(|from| (from as u32, (from + word.len()) as u32)).unwrap();
        let (plain, marks) = plain(text, &[at("boiler"), at("Blåser"), at("Ås")]);
        assert_eq!(plain, "… To fill up the boiler, open the tap Blåser Ås");
        assert_eq!(marks.into_iter().map(|mark| &plain[mark]).collect::<Vec<_>>(), ["boiler", "Blåser", "Ås"]);
        assert_eq!(super::plain("well-known 5 - 3", &[]).0, "well-known 5 3");
    }

    #[test]
    fn an_address_is_known_by_its_form() {
        for typed in ["https://vg.no", "www.vg.no", "vg.no/sport", "http://192.168.1.4:8080/"] {
            assert_eq!(is_address(typed), Some(true), "{typed}");
        }
        for typed in ["vg.no", "manual.pdf"] {
            assert_eq!(is_address(typed), Some(false), "{typed}");
        }
        for typed in ["oven", "the oven manual.pdf", "anna@vg.no", "3.5", "file:///etc", "", "."] {
            assert_eq!(is_address(typed), None, "{typed}");
        }
    }

    #[test]
    fn photos_come_first_for_who_asks_for_them() {
        for words in ["photos of leo", "leo Photo", "bilder fra hytta", "the video from the cabin"] {
            assert!(names_photos(words), "{words}");
        }
        for words in ["leo", "phone", "imagine"] {
            assert!(!names_photos(words), "{words}");
        }
    }

    #[test]
    fn a_sentence_is_for_the_ai_and_a_few_words_are_looked_for() {
        for words in ["What should we do this weekend?", "sunset?", "remind me to water the plants", "Når er det jul?"]
        {
            assert!(is_said_to_somebody(words), "{words}");
        }
        for words in ["dentist", "dentist with leo", "New event"] {
            assert!(!is_said_to_somebody(words), "{words}");
        }
    }

    #[test]
    fn what_says_when_it_will_be_is_to_add() {
        let today = jiff::civil::date(2026, 12, 26);
        let is_to_add = |words: &str, title: &str, day: &str, meanings: &[&str]| {
            let part = |meaning: &&str| json!({ "start": 0, "end": 1, "meaning": meaning });
            let draft = json!({
                "title": title, "when": { "type": "days", "first": day, "last": day }, "repeat": null, "repeats": null,
                "location": "", "people": [], "words": meanings.iter().map(part).collect::<Vec<_>>(),
            });
            super::is_to_add(words, &serde_json::from_value(draft).unwrap(), today)
        };
        assert!(is_to_add("Dentist on Friday", "Dentist", "2027-01-01", &["title", "when"]));
        assert!(is_to_add("Middag i dag", "Middag", "2026-12-26", &["title", "when"]));
        for words in ["What's on on Friday", "Hva skjer fredag", "Dentist on Friday?", "photos from Friday"] {
            assert!(!is_to_add(words, "Dentist", "2027-01-01", &["title", "when"]), "{words}");
        }
        assert!(!is_to_add("dentist", "dentist", "2026-12-26", &["title"]));
        assert!(!is_to_add("dentist yesterday", "dentist", "2026-12-25", &["title", "when"]));
        assert!(!is_to_add("friday", "", "2027-01-01", &["when"]));
    }

    #[test]
    fn long_texts_begin_near_the_word() {
        let long = format!("{}æøå the blåbær are ripe {}", "one two three ".repeat(30), "and more ".repeat(40));
        let at = long.find("blåbær").unwrap();
        let (text, marks) = around(&long, &[at..at + "blåbær".len(), long.len() - 5..long.len() - 1], 62);
        assert!(text.starts_with('…') && text.ends_with('…') && text.chars().count() < 65, "{text}");
        assert_eq!(marks.iter().map(|mark| &text[mark.clone()]).collect::<Vec<_>>(), ["blåbær"]);
        assert_eq!(around("", &[], 9), (String::new(), vec![]));
        assert_eq!(around("Leo's dentist", &[0..3], 62), ("Leo's dentist".into(), vec![0..3]));
    }
}
