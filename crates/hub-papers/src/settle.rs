//! Works out which day a letter means.

use jiff::{
    ToSpan,
    civil::{Date, ISOWeekDate, Time, Weekday},
};

use crate::form::{self, Day};

/// A day, and why somebody should look at it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    pub date: Date,
    pub doubt: Option<String>,
    /// Set if the letter meant a whole week, which `date` is the first day of.
    pub week_until: Option<Date>,
}

/// Something in a letter can be a little older than the letter, such as an invoice for a treatment.
const BEFORE: i32 = 45;

/// `anchor` is the date of the letter, or else the day it was handed in.
pub fn settle(day: &Day, anchor: Date) -> Option<Settled> {
    let sure = |date| Settled { date, doubt: None, week_until: None };
    let weekday = day.weekday.map(weekday);
    if let (Some(of_month), Some(month)) = (day.day, day.month) {
        let found = match day.year {
            Some(year) => Date::new(if year < 100 { year + 2000 } else { year }, month, of_month).ok(),
            None => {
                let earliest = anchor.saturating_sub(BEFORE.days());
                // Nine years, because the 29th of February can be far away.
                let mut years = (anchor.year() - 1..anchor.year() + 9)
                    .filter_map(|year| Date::new(year, month, of_month).ok())
                    .filter(|date| *date >= earliest);
                let next = years.next();
                match weekday {
                    // The weekday tells the year if it is one of the next two.
                    Some(weekday) => next
                        .filter(|date| date.weekday() == weekday)
                        .or_else(|| years.next().filter(|date| date.weekday() == weekday))
                        .or(next),
                    None => next,
                }
            }
        };
        if let Some(date) = found {
            let wrong = weekday.filter(|weekday| *weekday != date.weekday());
            let doubt = wrong.map(|weekday| {
                let (said, is) = (name(weekday), name(date.weekday()));
                format!("The document says {said}, but {} is a {is}", date.strftime("%-d %B %Y"))
            });
            return Some(Settled { doubt, ..sure(date) });
        }
    }
    if let Some(week) = day.week {
        let start = |year| ISOWeekDate::new(year, week, Weekday::Monday).ok().map(|monday| monday.date());
        let monday = match day.year {
            Some(year) => start(if year < 100 { year + 2000 } else { year }),
            None => (anchor.year() - 1..anchor.year() + 3)
                .filter_map(start)
                .find(|monday| *monday >= anchor.saturating_sub(BEFORE.days())),
        };
        if let Some(monday) = monday {
            return Some(match weekday {
                Some(weekday) => sure(monday.saturating_add(i32::from(weekday.to_monday_zero_offset()).days())),
                None => Settled { week_until: Some(monday.saturating_add(4.days())), ..sure(monday) },
            });
        }
    }
    if let Some(days) = day.days_after_letter {
        return Some(sure(anchor.checked_add(days.days()).ok()?));
    }
    let meaning = day.meaning.as_deref().and_then(|text| text.trim().parse::<Date>().ok());
    if let Some(date) = meaning {
        // What the model worked out by itself. A person should look at it.
        return Some(Settled {
            doubt: Some("Check the date. It wasn't complete in the document".into()),
            ..sure(date)
        });
    }
    if let Some(of_month) = day.day {
        let days = (0..400).filter_map(|ahead| anchor.checked_add(ahead.days()).ok());
        let mut fitting = days.filter(|date| date.day() == of_month && weekday.is_none_or(|w| w == date.weekday()));
        return fitting.next().map(sure);
    }
    let next = anchor.nth_weekday(1, weekday?).ok()?;
    Some(sure(next))
}

/// Such as "18:00", "18.00" or "18".
pub fn time(text: &str) -> Option<Time> {
    let mut parts = text.trim().split([':', '.']);
    let hour: i8 = parts.next()?.trim().parse().ok()?;
    let minute: i8 = parts.next().map_or(Some(0), |minute| minute.trim().parse().ok())?;
    Time::new(if hour == 24 { 0 } else { hour }, minute, 0, 0).ok()
}

pub fn weekday(day: form::Weekday) -> Weekday {
    match day {
        form::Weekday::Monday => Weekday::Monday,
        form::Weekday::Tuesday => Weekday::Tuesday,
        form::Weekday::Wednesday => Weekday::Wednesday,
        form::Weekday::Thursday => Weekday::Thursday,
        form::Weekday::Friday => Weekday::Friday,
        form::Weekday::Saturday => Weekday::Saturday,
        form::Weekday::Sunday => Weekday::Sunday,
    }
}

fn name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    const LETTER: Date = date(2026, 12, 18);

    fn on(day: Day) -> Date {
        let settled = settle(&day, LETTER).unwrap();
        assert_eq!(settled.doubt, None);
        settled.date
    }

    #[test]
    fn a_year_that_is_missing_is_found() {
        let day = |day, month| Day { day: Some(day), month: Some(month), ..Day::default() };
        assert_eq!(on(day(14, 1)), date(2027, 1, 14));
        assert_eq!(on(day(20, 12)), date(2026, 12, 20));
        assert_eq!(on(day(1, 12)), date(2026, 12, 1), "a treatment two weeks before the invoice");
        assert_eq!(on(day(29, 2)), date(2028, 2, 29));
        // The 14th of January is a Friday in 2028.
        assert_eq!(on(Day { weekday: Some(form::Weekday::Friday), ..day(14, 1) }), date(2028, 1, 14));
        assert_eq!(on(Day { year: Some(27), ..day(3, 2) }), date(2027, 2, 3));
    }

    #[test]
    fn a_weekday_that_does_not_fit_is_noticed() {
        let day = Day { day: Some(14), month: Some(1), weekday: Some(form::Weekday::Monday), ..Day::default() };
        let settled = settle(&day, LETTER).unwrap();
        assert_eq!(settled.date, date(2027, 1, 14));
        assert_eq!(settled.doubt.unwrap(), "The document says Monday, but 14 January 2027 is a Thursday");
    }

    #[test]
    fn weeks_and_other_ways_to_say_it() {
        let week = settle(&Day { week: Some(8), ..Day::default() }, LETTER).unwrap();
        assert_eq!((week.date, week.week_until), (date(2027, 2, 22), Some(date(2027, 2, 26))));
        let tuesday = Day { week: Some(2), weekday: Some(form::Weekday::Tuesday), ..Day::default() };
        assert_eq!(on(tuesday), date(2027, 1, 12));
        assert_eq!(on(Day { days_after_letter: Some(14), ..Day::default() }), date(2027, 1, 1));
        assert_eq!(on(Day { weekday: Some(form::Weekday::Friday), ..Day::default() }), date(2026, 12, 25));
        assert_eq!(on(Day { day: Some(10), ..Day::default() }), date(2027, 1, 10));
        assert!(settle(&Day { meaning: Some("2027-05-03".into()), ..Day::default() }, LETTER).unwrap().doubt.is_some());
        assert_eq!(settle(&Day::default(), LETTER), None);
    }

    #[test]
    fn times() {
        assert_eq!(time("18.30"), Time::new(18, 30, 0, 0).ok());
        assert_eq!(time("9"), Time::new(9, 0, 0, 0).ok());
        assert_eq!(time("later"), None);
    }
}
