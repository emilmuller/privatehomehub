//! What somebody asks the search for: words, and what people know from other mail programs, such as
//! `from:kari has:attachment after:2026-03-01`. All of it has to be true for one and the same mail.

use hub_protocol::mail::Place;
use hub_search::Folded;
use jiff::{Span, Timestamp, ToSpan, civil::Date, tz::TimeZone};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// For `to_tsquery`.
    pub words: Option<String>,
    /// Parts of a name or an address.
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub subject: Vec<String>,
    /// Parts of the name of a file.
    pub files: Vec<String>,
    pub has_files: Option<bool>,
    pub unread: Option<bool>,
    pub flagged: Option<bool>,
    pub muted: Option<bool>,
    /// Names of labels.
    pub labels: Vec<String>,
    pub since: Option<Timestamp>,
    pub until: Option<Timestamp>,
    pub place: Option<Place>,
}

/// One part of a search: what stands before the colon, if that means something, and the rest.
struct Part {
    not: bool,
    about: Option<String>,
    text: String,
    is_phrase: bool,
}

const ABOUT: [&str; 16] = [
    "from",
    "to",
    "cc",
    "subject",
    "has",
    "is",
    "in",
    "label",
    "filename",
    "before",
    "after",
    "older",
    "newer",
    "older_than",
    "newer_than",
    "since",
];

fn parts(text: &str) -> Vec<Part> {
    let mut parts = vec![];
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let (not, after) = match rest.strip_prefix('-') {
            Some(after) if after.starts_with(|c: char| c.is_alphanumeric() || c == '"') => (true, after),
            _ => (false, rest),
        };
        let about = after.split_once(':').filter(|(name, _)| ABOUT.contains(&name.to_lowercase().as_str()));
        let (about, after) = match about {
            // With a space behind the colon as well, the way people write.
            Some((name, after)) => (Some(name.to_lowercase()), after.trim_start()),
            None => (None, after),
        };
        let (text, is_phrase, after) = match after.strip_prefix('"') {
            Some(quoted) => match quoted.split_once('"') {
                Some((text, after)) => (text, true, after),
                None => (quoted, true, ""),
            },
            None => match after.split_once(char::is_whitespace) {
                Some((text, after)) => (text, false, after),
                None => (after, false, ""),
            },
        };
        if !text.trim().is_empty() {
            parts.push(Part { not, about, text: text.trim().to_owned(), is_phrase });
        }
        rest = after.trim_start();
    }
    parts
}

/// A word for `to_tsquery`. The beginning of it is enough, except inside a phrase.
fn query(text: &str, is_phrase: bool) -> Option<String> {
    let folded = Folded::new(text).text;
    let words: Vec<&str> = folded.split_whitespace().collect();
    match (words.len(), is_phrase) {
        (0, _) => None,
        (1, _) => Some(format!("{}:*", words[0])),
        (_, true) => Some(format!("({})", words.join(" <-> "))),
        (_, false) => {
            Some(format!("({})", words.iter().map(|word| format!("{word}:*")).collect::<Vec<_>>().join(" & ")))
        }
    }
}

/// A day such as `2026-03-01` or `2026/3/1`.
fn day(text: &str) -> Option<Date> {
    let parts: Vec<i16> = text.split(['-', '/', '.']).map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let [year, month, day] = parts[..] else { return None };
    Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()
}

/// A time such as `7d`, `2w`, `3m` or `1y`.
fn long(text: &str) -> Option<Span> {
    let unit = text.chars().last()?;
    let count: i32 = text[..text.len() - unit.len_utf8()].parse().ok().filter(|count| (1..=5000).contains(count))?;
    Some(match unit.to_ascii_lowercase() {
        'd' => count.days(),
        'w' => count.weeks(),
        'm' => count.months(),
        'y' => count.years(),
        _ => return None,
    })
}

fn place(name: &str) -> Option<Place> {
    Some(match name.to_lowercase().as_str() {
        "inbox" => Place::Inbox(None),
        "sent" => Place::Sent,
        "archive" => Place::Archive,
        "spam" | "junk" => Place::Spam,
        "trash" | "bin" => Place::Trash,
        "snoozed" => Place::Snoozed,
        "anywhere" => Place::Everywhere,
        _ => return None,
    })
}

impl Asked {
    pub fn of(text: &str, now: Timestamp, zone: &TimeZone) -> Self {
        let mut asked = Self::default();
        let mut words: Vec<String> = vec![];
        for part in parts(text) {
            let is_known = part.about.as_deref().is_some_and(|about| asked.take(about, &part, now, zone));
            if is_known {
                continue;
            }
            // What means nothing special is something to look for.
            let whole = match &part.about {
                Some(about) => format!("{about} {}", part.text),
                None => part.text.clone(),
            };
            if let Some(query) = query(&whole, part.is_phrase) {
                words.push(if part.not { format!("!{query}") } else { query });
            }
        }
        // Everything without a word is not what anybody looks for, but PostgreSQL does it.
        asked.words = (!words.is_empty()).then(|| words.join(" & "));
        asked
    }

    /// Whether it means something.
    fn take(&mut self, about: &str, part: &Part, now: Timestamp, zone: &TimeZone) -> bool {
        let text = part.text.to_lowercase();
        let ago = |span: Span| now.to_zoned_datetime(zone.clone()).checked_sub(span).ok().map(|at| at.timestamp());
        let begins = |day: Date| zone.to_timestamp(day.at(0, 0, 0, 0)).ok();
        match about {
            "from" if !part.not => self.from.push(text),
            "to" | "cc" if !part.not => self.to.push(text),
            "subject" if !part.not => self.subject.push(text),
            "filename" if !part.not => self.files.push(text),
            "label" if !part.not => self.labels.push(text),
            "has" if matches!(text.as_str(), "attachment" | "attachments" | "file" | "files") => {
                self.has_files = Some(!part.not);
            }
            "is" => match text.as_str() {
                "unread" => self.unread = Some(!part.not),
                "read" => self.unread = Some(part.not),
                "flagged" | "starred" => self.flagged = Some(!part.not),
                "muted" => self.muted = Some(!part.not),
                "snoozed" if !part.not => self.place = Some(Place::Snoozed),
                _ => return false,
            },
            "in" if !part.not => match place(&text) {
                Some(place) => self.place = Some(place),
                None => return false,
            },
            "before" | "older" => match day(&text).and_then(begins) {
                Some(at) => self.until = Some(at),
                None => return false,
            },
            "after" | "newer" | "since" => match day(&text).and_then(begins) {
                Some(at) => self.since = Some(at),
                None => return false,
            },
            "older_than" => match long(&text).and_then(ago) {
                Some(at) => self.until = Some(at),
                None => return false,
            },
            "newer_than" => match long(&text).and_then(ago) {
                Some(at) => self.since = Some(at),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// Whether it says something about single mails.
    pub fn is_about_mails(&self) -> bool {
        self.words.is_some()
            || self.since.is_some()
            || self.until.is_some()
            || self.has_files.is_some()
            || [&self.from, &self.to, &self.subject, &self.files].into_iter().any(|all| !all.is_empty())
    }

    /// Where to look: at what somebody named, if they do not look at one place already.
    pub fn place_in(&self, place: Place) -> Place {
        match self.place {
            Some(named) if place == Place::Everywhere => named,
            _ => place,
        }
    }
}

/// So that `ilike` takes every letter as it is.
pub fn as_part(text: &str) -> String {
    format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Asked {
        Asked::of(text, "2026-12-25T12:00:00Z".parse().unwrap(), &TimeZone::UTC)
    }

    #[test]
    fn plain_words_are_looked_for() {
        assert_eq!(of("Boat trip").words.as_deref(), Some("boat:* & trip:*"));
        assert_eq!(of("\"boat trip\" -sale").words.as_deref(), Some("(boat <-> trip) & !sale:*"));
        // What only looks like something special stays a word.
        assert_eq!(of("re: 12:30").from, Vec::<String>::new());
        assert!(of("in:kitchen").words.is_some_and(|words| words.contains("kitchen")));
        assert!(of("has:hope").has_files.is_none());
        assert_eq!(of("   "), Asked::default());
    }

    #[test]
    fn what_other_mail_programs_know_works_here() {
        let asked = of("from:Kari to: me@x.example subject:\"summer party\" has:attachment is:unread offer");
        assert_eq!((&asked.from[..], &asked.to[..]), (&["kari".to_owned()][..], &["me@x.example".to_owned()][..]));
        assert_eq!(asked.subject, ["summer party"]);
        assert_eq!((asked.has_files, asked.unread, asked.words.as_deref()), (Some(true), Some(true), Some("offer:*")));
        assert_eq!(of("-has:attachment").has_files, Some(false));
        assert_eq!(of("is:read").unread, Some(false));
        assert_eq!(of("in:trash").place_in(Place::Everywhere), Place::Trash);
        assert_eq!(of("in:trash").place_in(Place::Sent), Place::Sent);
        assert_eq!(of("filename:pdf label:Travel").labels, ["travel"]);
    }

    #[test]
    fn days_and_times_are_understood() {
        let at = |text: &str| Some(text.parse::<Timestamp>().unwrap());
        assert_eq!(of("after:2026-03-01").since, at("2026-03-01T00:00:00Z"));
        assert_eq!(of("before:2026/3/1").until, at("2026-03-01T00:00:00Z"));
        assert_eq!(of("newer_than:7d").since, at("2026-12-18T12:00:00Z"));
        assert_eq!(of("older_than:1y").until, at("2025-12-25T12:00:00Z"));
        assert!(of("older_than:soon").until.is_none() && of("before:yesterday").until.is_none());
    }
}
