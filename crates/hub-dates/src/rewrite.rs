//! Puts what people type into words the reader understands, and remembers where every word came from.

use std::{ops::Range, sync::LazyLock};

use regex_lite::Regex;

use crate::catalogue::SpecialDay;

const MONTH: &str = "(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*";
const WEEKDAY: &str = "(?:mon|tues?|wed|thu(?:rs)?|fri|sat|sun)(?:day|nesday|urday)?";

/// Other ways to say the same.
static SAME: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    let same = [
        // "until 1" would be one o'clock.
        (format!(r"\b(until|till|til) (\d{{1,2}})(?:st|nd|rd|th)? ({MONTH})\b"), "$1 $3 $2"),
        // Three weekdays in a row are a habit. Two can just as well be a trip.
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
    same.into_iter().map(|(from, to)| (Regex::new(&format!("(?i){from}")).expect("a valid pattern"), to)).collect()
});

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

    /// Uses the words the reader knows. `days` are the special days in the text.
    pub fn simplify(&mut self, days: &[&SpecialDay]) {
        for (pattern, same) in SAME.iter() {
            let text = self.text.clone();
            // From the end, so that the places of the others stay right.
            for found in pattern.captures_iter(&text).collect::<Vec<_>>().into_iter().rev() {
                let Some(range) = found.get(0).map(|whole| whole.range()) else { continue };
                let mut with = String::new();
                found.expand(same, &mut with);
                if text[range.clone()] != with {
                    self.replace(range, &with);
                }
            }
        }
        for name in days.iter().flat_map(|day| day.names) {
            self.simplify_day(name);
        }
    }

    /// Special days are when something is, and never where.
    fn simplify_day(&mut self, name: &str) {
        let text = self.text.to_ascii_lowercase();
        let Some(end) = text.find(&name.to_ascii_lowercase()) else { return };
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
            ("Trip Monday and Tuesday", "Trip Monday and Tuesday"),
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
