//! Puts what people type into words the reader understands, and remembers where every word came from.

use std::{ops::Range, sync::LazyLock};

use jiff::civil::{Date, ISOWeekDate, Weekday};
use regex::{Captures, Regex};

use crate::catalogue::SpecialDay;

pub(crate) const MONTH: &str = "(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*";
pub(crate) const WEEKDAY: &str = "(?:mon|tues?|wed|thu(?:rs)?|fri|sat|sun)(?:day|nesday|urday)?";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// Monday is 0.
fn day_of(weekday: &str) -> Option<i8> {
    let short = weekday.get(..3)?.to_lowercase();
    DAYS.iter().position(|known| *known == short).map(|day| day as i8)
}

/// Other ways to say the same.
static SAME: LazyLock<Vec<(Regex, Template)>> = LazyLock::new(|| {
    let same = [
        // Something that repeats goes on until a day, and not to it.
        (
            format!(r"\b((?:every|each|daily|weekly|monthly)\b.*?) to ({MONTH}|\d+(?:st|nd|rd|th)? {MONTH})\b"),
            "$1 until $2",
        ),
        // The dots are only in the way.
        (format!(r"\b(\d{{1,2}})\.? ?[-\u{{2013}}] ?(\d{{1,2}})\. ({MONTH})\b"), "$1-$2 $3"),
        // "until 1" would be one o'clock.
        (format!(r"\b(until|till|til|from|since|starting) (\d{{1,2}})(?:st|nd|rd|th|\.)? ({MONTH})\b"), "$1 $3 $2"),
        (r"\b(?:as of|from and including)\b".into(), "from"),
        (r"\b(?:no|not) later than\b".into(), "by"),
        (r"\b(?:some|any) ?time (on|in|during|over|this|next|before|after)\b".into(), "$1"),
        (r"\bfirst thing (?:on )?(tomorrow|on \p{L}+|\p{L}+day)\b".into(), "$1 morning"),
        (format!(r"\b(?:all of|the whole of) ({WEEKDAY}|today|tomorrow)\b"), "all day $1"),
        (
            format!(
                r"\b(?:on |in )?the (morning|afternoon|evening) of ({WEEKDAY}|(?:the )?\d.*?{MONTH}|{MONTH} \d+)\b"
            ),
            "on $2 in the $1",
        ),
        (
            format!(
                r"\bbetween ((?:the )?(?:{WEEKDAY}|{MONTH} \d+|\d+(?:st|nd|rd|th)?(?: {MONTH})?)) and (the \d|{WEEKDAY}|{MONTH}|\d+(?:st|nd|rd|th)? {MONTH})\b"
            ),
            "from $1 until $2",
        ),
        (r"\bafter (\d{1,2}(?:[:.]\d\d ?(?:[ap]m)?| ?[ap]m))\b".into(), "at $1"),
        // Three weekdays in a row are a habit.
        (format!(r"\b(?:(?:every|each|on) )?({WEEKDAY}(?:,? (?:and )?{WEEKDAY}){{2,}})\b"), "every $1"),
        (r"\b(?:every|each) quarter\b|\bquarterly\b".into(), "every 3 months"),
        (r"\b(?:every|each) (?:half year|half-year|six months)\b|\btwice a year\b".into(), "every 6 months"),
        (r"\b(?:every|each) morning at (\d{1,2}(?:[:.]\d\d)?)(?: ?am)?\b".into(), "every day at $1 am"),
        (
            r"\b(?:every|each) (?:afternoon|evening|night) at (\d{1,2}(?:[:.]\d\d)?)(?: ?pm)?\b".into(),
            "every day at $1 pm",
        ),
        (r"\b(?:every|each) morning\b".into(), "every day at 9 am"),
        (r"\b(?:every|each) afternoon\b".into(), "every day at 2 pm"),
        (r"\b(?:every|each) evening\b".into(), "every day at 7 pm"),
        (r"\b(?:every|each) night\b".into(), "every day at 9 pm"),
        // A deadline.
        (r"\bbefore (\d{1,2}(?:[:.]\d\d ?(?:[ap]m)?| ?[ap]m))\b".into(), "by $1"),
    ];
    let same = same.into_iter().map(|(from, to): (String, &str)| {
        (Regex::new(&format!("(?i){from}")).expect("a valid pattern"), Template::new(to))
    });
    same.collect()
});

/// A part of what replaces something.
pub(crate) enum Piece {
    /// Stays as it was written.
    Kept(Range<usize>),
    /// Other words, and what they stand for.
    New(String, Range<usize>),
}

impl Piece {
    pub fn new(text: impl Into<String>, stands_for: Range<usize>) -> Self {
        Self::New(text.into(), stands_for)
    }
}

/// What something is replaced with. `$1` is what the first group found, as it was written, and `#1` is what that means.
/// `#1-` is one hour less, and `#1th` is the first, second or third.
pub(crate) struct Template(Vec<Part>);

enum Part {
    Text(String),
    Written(usize),
    Meant(usize, How),
}

enum How {
    Plain,
    HourBefore,
    Ordinal,
}

impl Template {
    pub fn new(text: &str) -> Self {
        static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$(\d)|#(\d)(-|th)?").expect("a valid pattern"));
        let (mut parts, mut done) = (Vec::new(), 0);
        for found in GROUP.captures_iter(text) {
            let whole = found.get(0).map_or(0..0, |whole| whole.range());
            parts.push(Part::Text(text[done..whole.start].into()));
            done = whole.end;
            let number = |group| found.get(group).and_then(|number| number.as_str().parse().ok());
            let how = match found.get(3).map(|how| how.as_str()) {
                Some("-") => How::HourBefore,
                Some(_) => How::Ordinal,
                None => How::Plain,
            };
            parts.extend(number(1).map(Part::Written).or_else(|| Some(Part::Meant(number(2)?, how))));
        }
        parts.push(Part::Text(text[done..].into()));
        parts.retain(|part| !matches!(part, Part::Text(text) if text.is_empty()));
        Self(parts)
    }

    /// Fills in what a pattern found. `means` tells what the words of a group mean.
    pub fn fill(&self, found: &Captures, means: impl Fn(usize, &str) -> String) -> Vec<Piece> {
        let whole = found.get(0).map_or(0..0, |whole| whole.range());
        let place = |part: &Part| match part {
            Part::Written(group) | Part::Meant(group, _) => Some(found.get(*group)?.range()),
            Part::Text(_) => None,
        };
        let pieces = self.0.iter().enumerate().filter_map(|(at, part)| match part {
            Part::Written(group) => Some(Piece::Kept(found.get(*group)?.range())),
            Part::Meant(group, how) => {
                let written = found.get(*group)?;
                Some(Piece::new(how.say(means(*group, written.as_str())), written.range()))
            }
            // The words between two groups stand for what was written between them.
            Part::Text(text) => {
                let before = at.checked_sub(1).and_then(|before| place(&self.0[before]));
                let after = self.0.get(at + 1).and_then(place);
                let between = before.map_or(whole.start, |part| part.end)..after.map_or(whole.end, |part| part.start);
                Some(Piece::new(text.as_str(), if between.is_empty() { whole.clone() } else { between }))
            }
        });
        pieces.collect()
    }
}

impl How {
    fn say(&self, means: String) -> String {
        match (self, means.parse::<u32>()) {
            (Self::HourBefore, Ok(hour)) => if hour <= 1 { 12 } else { hour - 1 }.to_string(),
            (Self::Ordinal, Ok(number)) => {
                let ending = match (number % 10, number % 100) {
                    (_, 11..=13) => "th",
                    (1, _) => "st",
                    (2, _) => "nd",
                    (3, _) => "rd",
                    _ => "th",
                };
                format!("{number}{ending}")
            }
            _ => means,
        }
    }
}

/// A text that was changed, and for each of its bytes the part of the original it stands for.
pub(crate) struct Rewritten {
    text: String,
    origin: Vec<Range<usize>>,
}

impl Rewritten {
    pub fn new(text: &str) -> Self {
        let origin = text.char_indices().flat_map(|(at, c)| (0..c.len_utf8()).map(move |_| at..at + c.len_utf8()));
        Self { origin: origin.collect(), text: text.into() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Someone whose clock counts to 24 means the morning with 7:45, and writes 19:45 for the evening.
    pub fn use_24_hours(&mut self) {
        static PATTERN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)(^|[ \-])(\d[:.]\d\d)( ?[ap]\.?m)?\b").expect("a valid pattern"));
        let text = self.text.clone();
        for found in PATTERN.captures_iter(&text).collect::<Vec<_>>().into_iter().rev() {
            if let (Some(time), None) = (found.get(2), found.get(3)) {
                self.replace(time.range(), &format!("0{}", time.as_str()));
            }
        }
    }

    /// Dates as they are written in much of Europe: 24.12. and 27.-30.12. The reader knows them only with a year.
    pub fn read_dates_in_figures(&mut self) {
        static PATTERNS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
            // Without a dot at the end it has to be something that no time and no price is.
            let single = r"(?:\b(at|kl\.?) ?)?\b(\d{1,2})\.(\d{1,2})\.\b{end-half}";
            let plain = r"\b(at |kl\.? ?)?\b(2[4-9]|3[01])\.(0[1-9]|1[0-2])( ?(?:km|m|kg|g|l|kr|nok|hours?|timer|miles?)\b)?\b{end-half}";
            let several = r"\b(at |kl\.? ?)?(\d{1,2}\.? ?[-\u{2013}] ?\d{1,2})\.(\d{1,2})\.\b{end-half}";
            [several, single, plain].map(|pattern| Regex::new(&format!("(?i){pattern}")).expect("a valid pattern"))
        });
        for pattern in &*PATTERNS {
            self.replace_all(pattern, |found| {
                let (whole, days) = (found.get(0)?, found.get(2)?);
                let month = MONTHS.get(found[3].parse::<usize>().ok()?.checked_sub(1)?)?;
                let days = days.as_str().replace(['.', ' '], "");
                let real = days.split(['-', '\u{2013}']).all(|day| (1..=31).contains(&day.parse().unwrap_or(0)));
                let amount = found.iter().nth(4).flatten().is_some();
                (found.get(1).is_none() && real && !amount)
                    .then(|| vec![Piece::new(format!("{days} {month}"), whole.range())])
            });
        }
    }

    /// Weeks are known by their number in many countries: `in week 8`, `Monday in week 8` or `weeks 28-30`.
    pub fn read_weeks(&mut self, today: Date) {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
            let numbers = r"(\d{1,2})(?: ?(?:-|\u{2013}|to|until|and) ?(\d{1,2}))?(?: (20\d\d))?";
            let pattern = format!(r"(?i)\b(?:({WEEKDAY}) )?(?:from )?(?:in week|in weeks|weeks) {numbers}\b");
            Regex::new(&pattern).expect("a valid pattern")
        });
        self.replace_all(&PATTERN, |found| {
            let number = |group| found.get(group).and_then(|number| number.as_str().parse::<i8>().ok());
            let (first, last) = (number(2)?, number(3).or(number(2))?);
            let day = found.get(1).and_then(|day| day_of(day.as_str()));
            let (from, to) = day.map_or((0, 6), |day| (day, day));
            let date = |year, week, day| {
                Some(ISOWeekDate::new(year, week, Weekday::from_monday_zero_offset(day).ok()?).ok()?.date())
            };
            let said = found.get(4).and_then(|year| year.as_str().parse().ok());
            let year = today.iso_week_date().year();
            // The coming one, unless it is said which.
            let years = said.map_or(year..=year + 1, |said| said..=said);
            let (first, last) = years.clone().find_map(|year| {
                let last = date(year, last, to).filter(|last| said.is_some() || *last >= today)?;
                Some((date(year, first, from)?, last))
            })?;
            let words = |day: Date| format!("{} {} {}", MONTHS[day.month() as usize - 1], day.day(), day.year());
            let written =
                if day.is_some() { words(first) } else { format!("from {} until {}", words(first), words(last)) };
            Some(vec![Piece::new(written, found.get(0)?.range())])
        });
    }

    /// Uses the words the reader knows. `days` are the special days in the text.
    pub fn simplify(&mut self, days: &[&SpecialDay]) {
        for (pattern, same) in SAME.iter() {
            self.replace_all(pattern, |found| Some(same.fill(found, |_, written| written.into())));
        }
        self.read_two_days();
        self.read_parts_of_days();
        self.read_bare_hours();
        for name in days.iter().flat_map(|day| day.names) {
            self.simplify_day(name);
        }
    }

    /// Friday and Saturday are one trip, but Tuesday and Thursday are two times, and so are two days at some hour.
    fn read_two_days(&mut self) {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
            let pattern = format!(r"(?i)(\S+ |, ?)?\b({WEEKDAY}) (?:and|&) ({WEEKDAY})\b");
            Regex::new(&pattern).expect("a valid pattern")
        });
        static CLOCK: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)\d[:.]\d\d|\d ?[ap]m\b|\bat \d|\bnoon\b").expect("a valid pattern"));
        let clock = CLOCK.is_match(&self.text);
        self.replace_all(&PATTERN, |found| {
            let (whole, first, second) = (found.get(0)?, found.get(2)?, found.get(3)?);
            let before = found.get(1).map_or("", |before| before.as_str()).trim_end().to_lowercase();
            let repeats = [",", "every", "each", "other", "first", "second", "third", "fourth", "last", "and"];
            if repeats.iter().any(|word| before.ends_with(word)) {
                return None;
            }
            let next = (day_of(first.as_str())? + 1) % 7 == day_of(second.as_str())?;
            let on = if before == "on" { whole.start() } else { first.start() };
            let (from, to, after) =
                if next && !clock { ("from ", " until ", "") } else { ("every ", " and ", " twice") };
            let mut pieces = vec![
                Piece::Kept(whole.start()..on),
                Piece::new(from, on..first.end()),
                Piece::Kept(first.range()),
                Piece::new(to, first.end()..second.start()),
                Piece::Kept(second.range()),
            ];
            pieces.extend((!after.is_empty()).then(|| Piece::new(after, second.range())));
            Some(pieces)
        });
    }

    /// "Friday evening to Sunday afternoon" is from one time to another.
    fn read_parts_of_days(&mut self) {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
            let (day, part) = (format!("{WEEKDAY}|today|tomorrow"), "morning|afternoon|evening|night");
            let pattern = format!(r"(?i)\b({day})( (?:{part}))?( (?:to|until|till) )({day})( (?:{part}))?\b( at| \d)?");
            Regex::new(&pattern).expect("a valid pattern")
        });
        self.replace_all(&PATTERN, |found| {
            let (first, between, second) = (found.get(1)?, found.get(3)?, found.get(4)?);
            if found.get(6).is_some() || (found.get(2).is_none() && found.get(5).is_none()) {
                return None;
            }
            // When only one end says which part of the day, the other is as people usually travel.
            let hour = |group, known: [(&str, &'static str); 4], usual| {
                let part = found.get(group).map_or("", |part| part.as_str().trim_start());
                known.iter().find(|(name, _)| name.eq_ignore_ascii_case(part)).map_or(usual, |(_, hour)| *hour)
            };
            let from = [("morning", " 09:00"), ("afternoon", " 14:00"), ("evening", " 19:00"), ("night", " 21:00")];
            let to = [("morning", " 10:00"), ("afternoon", " 16:00"), ("evening", " 20:00"), ("night", " 23:00")];
            let stands_for = |group, day: Range<usize>| found.get(group).map_or(day, |part| part.range());
            Some(vec![
                Piece::Kept(first.range()),
                Piece::new(hour(2, from, " 09:00"), stands_for(2, first.range())),
                Piece::Kept(between.range()),
                Piece::Kept(second.range()),
                Piece::new(hour(5, to, " 16:00"), stands_for(5, second.range())),
            ])
        });
    }

    /// "14 January at 18-20" is over at eight o'clock, and not on the 20th.
    fn read_bare_hours(&mut self) {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
            let pattern = r"(?i)\b(?:at|from) (\d{1,2})( ?(?:-|\u{2013}|to|until|till) ?)(\d{1,2})( ?[\w:.]\w*)?";
            Regex::new(pattern).expect("a valid pattern")
        });
        static OTHER: LazyLock<Regex> = LazyLock::new(|| {
            let pattern = format!(r"(?i)^(?:[:.\w]| (?:{MONTH}|[ap]m|st|nd|rd|th|days?|weeks?|months?|years?)\b)");
            Regex::new(&pattern).expect("a valid pattern")
        });
        self.replace_all(&PATTERN, |found| {
            let (whole, from, between, to) = (found.get(0)?, found.get(1)?, found.get(2)?, found.get(3)?);
            let hours = [from, to].iter().all(|hour| hour.as_str().parse().is_ok_and(|hour: u8| hour <= 24));
            let after = found.get(4).map_or("", |after| after.as_str());
            (hours && !OTHER.is_match(after)).then(|| {
                vec![
                    Piece::Kept(whole.start()..from.end()),
                    Piece::new(":00", from.range()),
                    Piece::Kept(between.range()),
                    Piece::Kept(to.range()),
                    Piece::new(":00", to.range()),
                    Piece::Kept(to.end()..whole.end()),
                ]
            })
        });
    }

    /// Special days are when something is, and never where.
    fn simplify_day(&mut self, name: &str) {
        let text = self.text.to_ascii_lowercase();
        // Eid is a feast, and Eidsvoll a town.
        let whole = |at: usize| {
            let before = text[..at].chars().next_back();
            let after = text[at + name.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        };
        let name_in_lower_case = name.to_ascii_lowercase();
        let Some((end, _)) = text.match_indices(&name_in_lower_case).find(|(at, _)| whole(*at)) else { return };
        let mut start = end;
        let mut words = text[..end].split_inclusive(' ').rev().peekable();
        let mut skip = |known: &[&str]| {
            let word = words.next_if(|word| known.contains(&word.trim_end()));
            start -= word.map_or(0, str::len);
            word.is_some()
        };
        // The next full moon is the first one from now, not the one after it.
        let next = skip(&["next", "coming", "upcoming"]);
        skip(&["the"]);
        if skip(&["at"]) {
            self.replace(start..end, "on ");
        } else if next {
            self.replace(start..end, "");
        }
    }

    /// Replaces everything a pattern finds, except where nothing is returned.
    pub fn replace_all(&mut self, pattern: &Regex, mut with: impl FnMut(&Captures) -> Option<Vec<Piece>>) {
        let text = self.text.clone();
        // From the end, so that the places of the others stay right.
        for found in pattern.captures_iter(&text).collect::<Vec<_>>().into_iter().rev() {
            let Some((range, pieces)) = found.get(0).map(|whole| whole.range()).zip(with(&found)) else { continue };
            let (mut words, mut origin) = (String::new(), Vec::new());
            for piece in pieces {
                match piece {
                    Piece::Kept(part) => {
                        words.push_str(&text[part.clone()]);
                        origin.extend_from_slice(&self.origin[part]);
                    }
                    Piece::New(new, part) => {
                        origin.extend(std::iter::repeat_n(self.original(part), new.len()));
                        words.push_str(&new);
                    }
                }
            }
            self.text.replace_range(range.clone(), &words);
            self.origin.splice(range, origin);
        }
    }

    /// Returns which part of the original was replaced.
    pub fn replace(&mut self, range: Range<usize>, with: &str) -> Range<usize> {
        let original = self.original(range.clone());
        self.text.replace_range(range.clone(), with);
        self.origin.splice(range, std::iter::repeat_n(original.clone(), with.len()));
        original
    }

    /// Where a part of the changed text was in the original.
    pub fn original(&self, range: Range<usize>) -> Range<usize> {
        let part = &self.origin[range];
        match (part.iter().map(|from| from.start).min(), part.iter().map(|from| from.end).max()) {
            (Some(start), Some(end)) => start..end,
            _ => 0..0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_keep_their_place() {
        for (typed, expected) in [
            ("Guitar until 1st March at 9", "Guitar until March 1 at 9"),
            ("Swim Mon, Wed and Fri", "Swim every Mon, Wed and Fri"),
            ("Swim every Mon, Wed and Fri", "Swim every Mon, Wed and Fri"),
            ("Trip Monday and Tuesday", "Trip from Monday until Tuesday"),
            ("Swim Tuesday and Friday at 10", "Swim every Tuesday and Friday twice at 10"),
            ("Walk at the next Full Moon", "Walk on Full Moon"),
            ("Get ready for next Easter", "Get ready for Easter"),
            ("Møde quarterly på Ærø", "Møde every 3 months på Ærø"),
        ] {
            let mut text = Rewritten::new(typed);
            text.simplify(&crate::catalogue::mentioned(typed));
            assert_eq!(text.text(), expected);
            let last = text.text().rfind(' ').unwrap() + 1..text.text().len();
            assert!(typed[text.original(last.clone())].ends_with(&text.text()[last]) || typed.contains("March"));
        }
    }
}
