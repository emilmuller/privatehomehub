//! Days that a text names, next to what is in the calendar then.
//!
//! A letter from school names three days, and somebody enters only the first one. Whoever reads the letter and the calendar
//! one after the other easily misses that, and small models nearly always do. So the hub puts both next to each other, for
//! any text and without deciding what it means. A day can also be missing from the calendar for a good reason.

use std::{collections::BTreeMap, fmt::Write as _};

use hub_words::shortened;
use jiff::civil::Date;

/// So many days of one text. With more of them it is a timetable.
const MOST_OF_ONE: usize = 12;

/// One text that can name days.
pub struct Text<'a> {
    pub about: &'a str,
    pub text: &'a str,
    /// Days that the hub keeps track of anyway, such as when a task is due.
    pub known: Vec<Date>,
}

/// Every text that names a day after today without anything in the calendar, with all the days that it names. `on` is what
/// people have entered for each day.
pub fn beside_the_calendar(texts: &[Text], on: &BTreeMap<Date, Vec<String>>, today: Date, until: Date) -> String {
    let mut lines = String::new();
    let mut before = Vec::new();
    for Text { about, text, known } in texts {
        let mut days = hub_dates::days_in(text, today);
        days.retain(|day| *day > today && *day < until && !known.contains(day));
        // The same letter can be in an event and in what is new.
        let is_known = |day: &Date| on.contains_key(day) || before.contains(day);
        if days.iter().all(is_known) || days.len() > MOST_OF_ONE {
            continue;
        }
        let _ = writeln!(lines, "- “{}”", shortened(about, 100));
        for day in &days {
            let what = on.get(day).map_or("nothing in the calendar".into(), |some| shortened(&some.join(", "), 100));
            let _ = writeln!(lines, "  {}: {what}", day.strftime("%A %Y-%m-%d"));
        }
        before.extend(days);
    }
    lines
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn days_that_are_only_in_a_text_stand_out() {
        let on = BTreeMap::from([
            (date(2026, 12, 30), vec!["Skating, Leo's class".into()]),
            (date(2027, 1, 13), vec!["Dentist".into(), "Choir".into()]),
        ]);
        let beside = |text: &str, known: Vec<Date>| {
            let text = Text { about: "Skating, Leo's class", text, known };
            beside_the_calendar(&[text], &on, date(2026, 12, 27), date(2027, 7, 1))
        };
        let letter = "Leo's class goes skating three times, on 30 December, 6 January and 13 January.";
        let expected = "- “Skating, Leo's class”\n  Wednesday 2026-12-30: Skating, Leo's class\n  \
                        Wednesday 2027-01-06: nothing in the calendar\n  Wednesday 2027-01-13: Dentist, Choir\n";
        assert_eq!(beside(letter, vec![]), expected);
        assert_eq!(beside("The trip is on 30 December.", vec![]), "", "it is in the calendar");
        assert_eq!(beside("The trip was on 12 December, and today is the 27 December.", vec![]), "", "it is over");
        assert_eq!(beside("Renew the passport, due 2027-01-15", vec![date(2027, 1, 15)]), "", "the task says it");
        assert_eq!(beside("The bus leaves at 9.", vec![]), "");

        let text = || Text { about: "Letter", text: letter, known: vec![] };
        let twice = beside_the_calendar(&[text(), text()], &on, date(2026, 12, 27), date(2027, 7, 1));
        assert_eq!(twice.matches("Letter").count(), 1, "{twice}");
    }
}
