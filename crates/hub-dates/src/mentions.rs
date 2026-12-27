//! Finds the days that a text speaks of, such as the notes of an event or a letter from school that somebody has pasted.
//!
//! Only days that say which one they are count, and not “Friday” or “next week”. A text can be in any of the languages whose
//! months are known here, and nobody has to say which one it is.

use std::sync::LazyLock;

use jiff::{ToSpan, civil::Date};
use regex::Regex;

/// The names of the months and what is short for them. Words that also mean something else next to a number are left out,
/// such as “des” or “ago”.
const MONTHS: [&str; 12] = [
    "january|januar|januari|janvier|jänner|enero|gennaio|janeiro|stycznia|tammikuuta|jan",
    "february|februar|februari|février|feber|febrero|febbraio|fevereiro|lutego|helmikuuta|feb|févr",
    "march|mars|märz|maart|marzo|março|marca|marts|maaliskuuta|mar|mär",
    "april|avril|abril|aprile|kwietnia|huhtikuuta|apr|avr",
    "may|mai|maj|mei|mayo|maggio|maio|maja|toukokuuta",
    "june|juni|juin|junio|giugno|junho|czerwca|kesäkuuta|jun",
    "july|juli|juillet|julio|luglio|julho|lipca|heinäkuuta|jul|juil",
    "august|augusti|augustus|août|agosto|sierpnia|elokuuta|aug",
    "september|septembre|septiembre|settembre|setembro|września|syyskuuta|sept|sep",
    "october|oktober|octobre|octubre|ottobre|outubro|października|lokakuuta|oct|okt",
    "november|novembre|noviembre|novembro|listopada|marraskuuta|nov",
    "december|desember|dezember|décembre|diciembre|dicembre|dezembro|grudnia|joulukuuta|dec|dez",
];

struct Patterns {
    /// 2027-01-06
    iso: Regex,
    /// 6.1.2027, and 06.01. without a year. With one digit less, that could be a price at the end of a sentence.
    figures: Regex,
    /// 6 January, 6., 13. og 20. januar 2027, 6 de enero
    before: Regex,
    /// January 6, 13 and 20, 2027
    after: Regex,
    months: Vec<Regex>,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let new = |pattern: &str| Regex::new(&format!("(?i){pattern}")).expect("a valid pattern");
    let day = r"\d{1,2}(?:st|nd|rd|th|er|º)?\b\.?";
    let joint = r"(?:\s*(?:,|&|\band\b|\bog\b|\boch\b|\bund\b|\ben\b|\bet\b|\by\b|\be\b|\bi\b|\bja\b|[-–])\s*)+";
    let days = format!("{day}(?:{joint}{day})*");
    let months = MONTHS.join("|");
    Patterns {
        iso: new(r"\b(20\d\d)-(\d\d)-(\d\d)\b"),
        figures: new(r"\b(?:(\d{1,2})\.(\d{1,2})\.(20\d\d)\b|(\d\d)\.(\d\d)\.(?:\s|$|[,;)–-]))"),
        before: new(&format!(
            r"\b({days})\s+(?:(?:of|de|di)\s+)?({months})\b\.?(?:,?\s+(?:(?:de|del)\s+)?(20\d\d)\b)?"
        )),
        after: new(&format!(r"\b({months})\b\.?\s+({days})(?:,?\s+(20\d\d)\b)?")),
        months: MONTHS.iter().map(|names| new(&format!("^(?:{names})$"))).collect(),
    }
});

/// The days in a text, each of them once and the earliest first. Without a year, it's the next time that this day comes, or
/// the last one if that was only a few weeks ago.
pub fn days_in(text: &str, today: Date) -> Vec<Date> {
    let patterns = &*PATTERNS;
    let number = |text: &str| text.parse::<i8>().ok();
    let on = |year: Option<&str>, month: i8, day: i8| match year.and_then(|year| year.parse().ok()) {
        Some(year) => Date::new(year, month, day).ok(),
        None => {
            let recently = today.saturating_sub(6.weeks());
            let years = [today.year() - 1, today.year(), today.year() + 1];
            years.into_iter().filter_map(|year| Date::new(year, month, day).ok()).find(|day| *day >= recently)
        }
    };
    let mut all = Vec::new();
    for found in patterns.iso.captures_iter(text) {
        all.extend(number(&found[2]).zip(number(&found[3])).and_then(|(month, day)| on(Some(&found[1]), month, day)));
    }
    for found in patterns.figures.captures_iter(text) {
        let group = |at| found.get(at).map(|part| part.as_str());
        let (day, month) = (group(1).or(group(4)), group(2).or(group(5)));
        let both = day.and_then(number).zip(month.and_then(number));
        all.extend(both.and_then(|(day, month)| on(group(3), month, day)));
    }
    let before = patterns.before.captures_iter(text).map(|found| (found.get(1), found.get(2), found.get(3)));
    let after = patterns.after.captures_iter(text).map(|found| (found.get(2), found.get(1), found.get(3)));
    for (days, name, year) in before.chain(after) {
        let (Some(days), Some(name)) = (days, name) else { continue };
        let Some(month) = patterns.months.iter().position(|names| names.is_match(name.as_str())) else { continue };
        // From the 6th to the 8th is one thing that begins on the 6th.
        let first_of_each = days.as_str().split([',', '&']).flat_map(|part| part.split(char::is_whitespace));
        let mut goes_on = false;
        for part in first_of_each.filter(|part| !part.is_empty()) {
            let (from, to) = part.split_once(['-', '–']).map_or((part, None), |(from, to)| (from, Some(to)));
            let digits = from.trim_matches(|letter: char| !letter.is_ascii_digit());
            let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
            if !std::mem::replace(&mut goes_on, to == Some("")) {
                all.extend(number(&digits).and_then(|day| on(year.map(|year| year.as_str()), month as i8 + 1, day)));
            }
        }
    }
    all.sort_unstable();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn a_text_says_which_days_it_is_about() {
        let days = |text: &str| -> Vec<String> {
            days_in(text, date(2026, 12, 27)).iter().map(|day| day.strftime("%y-%m-%d").to_string()).collect()
        };
        let three = ["26-12-30", "27-01-06", "27-01-13"];
        assert_eq!(days("Skating on 2026-12-30, 2027-01-06 and 2027-01-13, always from 9 to 11."), three);
        assert_eq!(days("Skøyter 30. desember, 6. januar og 13. januar, alltid fra 9 til 11."), three);
        assert_eq!(days("Eislaufen am 30.12.2026, am 06.01. und am 13.1.2027"), three);
        let two = ["27-01-06", "27-01-13"];
        for text in [
            "Klassen går på skøyter 6. og 13. januar kl. 9.30",
            "We go skating on 6 and 13 January 2027",
            "We go skating on January 6 and 13",
            "We go skating on Jan. 6th, and then again on the 13th of January.",
            "Patinage le 6 janvier et le 13 janvier 2027",
            "Patinaje el 6 y el 13 de enero de 2027: 6 de enero",
        ] {
            assert_eq!(days(text), two, "{text}");
        }
        assert_eq!(days("Vinterferie 22.-26. februar, the trip is on 8 - 10 May"), ["27-02-22", "27-05-08"]);
        assert_eq!(days("It was on 12 December, and before that on 3 August"), ["26-12-12", "27-08-03"]);
        for none in
            ["Costs 12.5.", "Call 22 33 44 55", "She may come at 6", "From 9 to 11", "Version 1.2.3", "30 February"]
        {
            assert_eq!(days(none), Vec::<String>::new(), "{none}");
        }
    }
}
