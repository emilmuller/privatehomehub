//! The repeats that can be put together from fields. Others are typed in words.

use hub_client::protocol::calendar::{Repeat, When};
use jiff::civil::{Date, Weekday};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Unit {
    Day,
    Week,
    Month,
    Year,
}

impl Unit {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Year];

    fn rule(self) -> &'static str {
        match self {
            Self::Day => "DAILY",
            Self::Week => "WEEKLY",
            Self::Month => "MONTHLY",
            Self::Year => "YEARLY",
        }
    }

    /// Such as `week` or `weeks`.
    pub fn name(self, count: u32) -> &'static str {
        match (self, count) {
            (Self::Day, 1) => "day",
            (Self::Day, _) => "days",
            (Self::Week, 1) => "week",
            (Self::Week, _) => "weeks",
            (Self::Month, 1) => "month",
            (Self::Month, _) => "months",
            (Self::Year, 1) => "year",
            (Self::Year, _) => "years",
        }
    }
}

/// Which day of a month.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum InMonth {
    /// Such as the 25th.
    Day(i8),
    /// Such as the fourth Friday, or the last one.
    Nth(i8, Weekday),
}

/// A repeat as it stands in the fields. Which day of the year it is follows from the day it begins on.
#[derive(Clone, PartialEq, Debug)]
pub struct Fields {
    pub every: u32,
    pub unit: Unit,
    pub weekdays: Vec<Weekday>,
    pub in_month: InMonth,
}

const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

fn code(day: Weekday) -> &'static str {
    WEEKDAYS[day.to_monday_zero_offset() as usize]
}

fn weekday(code: &str) -> Option<Weekday> {
    let index = WEEKDAYS.iter().position(|known| *known == code)?;
    Weekday::from_monday_zero_offset(index as i8).ok()
}

impl Fields {
    pub fn starting(day: Date) -> Self {
        Self { every: 1, unit: Unit::Week, weekdays: vec![day.weekday()], in_month: InMonth::Day(day.day()) }
    }

    /// Nothing if the rule says more than the fields can.
    pub fn read(repeat: &Repeat, day: Date) -> Option<Self> {
        let Repeat::Rule { rule } = repeat else { return None };
        let mut fields = Self::starting(day);
        for part in rule.split(';') {
            let (key, value) = part.split_once('=')?;
            match key {
                "FREQ" => fields.unit = *Unit::ALL.iter().find(|unit| unit.rule() == value)?,
                "INTERVAL" => fields.every = value.parse().ok().filter(|every| *every > 0)?,
                "BYDAY" if value.len() > 2 && !value.contains(',') => {
                    let (nth, code) = value.split_at(value.len() - 2);
                    let nth = nth.parse().ok().filter(|nth| *nth == -1 || (1..=4).contains(nth))?;
                    fields.in_month = InMonth::Nth(nth, weekday(code)?);
                }
                "BYDAY" => fields.weekdays = value.split(',').map(weekday).collect::<Option<_>>()?,
                "BYMONTHDAY" => fields.in_month = InMonth::Day(value.parse().ok().filter(|day| *day > 0)?),
                "BYMONTH" if value.parse() == Ok(day.month()) => {}
                _ => return None,
            }
        }
        let its_own = Self::starting(day);
        let fits = match fields.unit {
            Unit::Day => !rule.contains("BY"),
            Unit::Week => !rule.contains("BYMONTH") && fields.in_month == its_own.in_month,
            Unit::Month => !rule.contains("BYMONTH=") && fields.weekdays == its_own.weekdays,
            Unit::Year => !rule.contains("BYDAY") && fields.in_month == its_own.in_month,
        };
        fits.then_some(fields)
    }

    /// Only how much time is between them, for what does not depend on the calendar.
    pub fn distance(&self) -> Repeat {
        let mut rule = format!("FREQ={}", self.unit.rule());
        if self.every > 1 {
            rule += &format!(";INTERVAL={}", self.every);
        }
        Repeat::Rule { rule }
    }

    pub fn repeat(&self, day: Date) -> Repeat {
        let Repeat::Rule { mut rule } = self.distance() else { unreachable!("it is a rule") };
        rule += &match (self.unit, self.in_month) {
            (Unit::Day, _) => String::new(),
            (Unit::Week, _) => {
                let days = (0..7).filter_map(|at| Weekday::from_monday_zero_offset(at).ok());
                let days: Vec<_> = days.filter(|day| self.weekdays.contains(day)).map(code).collect();
                format!(";BYDAY={}", days.join(","))
            }
            (Unit::Month, InMonth::Day(day)) => format!(";BYMONTHDAY={day}"),
            (Unit::Month, InMonth::Nth(nth, weekday)) => format!(";BYDAY={nth}{}", code(weekday)),
            (Unit::Year, _) => format!(";BYMONTH={};BYMONTHDAY={}", day.month(), day.day()),
        };
        Repeat::Rule { rule }
    }
}

impl InMonth {
    /// What can be said about this day.
    pub fn choices(day: Date) -> Vec<Self> {
        let nth = (day.day() - 1) / 7 + 1;
        let is_last = day.day() + 7 > day.days_in_month();
        let counted = (nth <= 4).then_some(Self::Nth(nth, day.weekday()));
        let last = is_last.then_some(Self::Nth(-1, day.weekday()));
        [Some(Self::Day(day.day())), counted, last].into_iter().flatten().collect()
    }

    /// Such as `On the 25th` or `On the 4th Friday`.
    pub fn name(self, day: Date) -> String {
        let monthly = Fields { unit: Unit::Month, in_month: self, ..Fields::starting(day) };
        let words = hub_dates::describe(&When::Days { first: day, last: day }, &monthly.repeat(day));
        words.replacen("Every month on", "On", 1)
    }
}

pub fn name_of(day: Weekday) -> &'static str {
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

/// Whether two rules say the same, whatever comes first.
pub fn is_same(one: &str, other: &str) -> bool {
    let parts = |rule: &str| {
        let mut parts: Vec<String> = rule.split(';').filter(|part| *part != "INTERVAL=1").map(Into::into).collect();
        parts.sort_unstable();
        parts
    };
    parts(one) == parts(other)
}

/// On how many days of the week a rule is, if it says so.
pub fn weekdays(repeat: &Repeat) -> usize {
    let Repeat::Rule { rule } = repeat else { return 0 };
    rule.split(';').find_map(|part| part.strip_prefix("BYDAY=")).map_or(0, |days| days.split(',').count())
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn rule(text: &str) -> Repeat {
        Repeat::Rule { rule: text.into() }
    }

    #[test]
    fn what_the_fields_say_is_read_back() {
        // The fourth and last Friday of its month.
        let friday = date(2026, 12, 25);
        for (_, common) in hub_dates::common_repeats(friday) {
            let fields = Fields::read(&rule(&common), friday).unwrap_or_else(|| panic!("{common}"));
            assert_eq!(fields.repeat(friday), rule(&common));
        }
        let every =
            Fields { every: 3, weekdays: vec![Weekday::Wednesday, Weekday::Monday], ..Fields::starting(friday) };
        assert_eq!(every.repeat(friday), rule("FREQ=WEEKLY;INTERVAL=3;BYDAY=MO,WE"));
        assert_eq!(Fields::read(&rule("FREQ=WEEKLY"), friday), Some(Fields::starting(friday)));
        // Another day than the one it begins on so far.
        for other in ["FREQ=MONTHLY;BYDAY=2TU", "FREQ=MONTHLY;BYDAY=-1SU", "FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=1"] {
            let fields = Fields::read(&rule(other), friday).unwrap_or_else(|| panic!("{other}"));
            assert_eq!(fields.repeat(friday), rule(other));
        }
    }

    #[test]
    fn what_the_fields_cannot_say_is_left_to_words() {
        let friday = date(2026, 12, 25);
        for more in [
            "FREQ=DAILY;COUNT=3",
            "FREQ=MONTHLY;BYMONTHDAY=-1",
            "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=24",
            "FREQ=YEARLY;BYDAY=1MO;BYMONTH=9",
            "FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1",
        ] {
            assert_eq!(Fields::read(&rule(more), friday), None, "{more}");
        }
    }

    #[test]
    fn a_month_has_a_day_by_its_number_or_by_its_place() {
        let names = |day| InMonth::choices(day).into_iter().map(|choice| choice.name(day)).collect::<Vec<_>>();
        assert_eq!(names(date(2026, 12, 25)), ["On the 25th", "On the 4th Friday", "On the last Friday"]);
        assert_eq!(names(date(2026, 12, 31)), ["On the 31st", "On the last Thursday"]);
    }
}
