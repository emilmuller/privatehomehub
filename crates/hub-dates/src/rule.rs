//! The repeats that can be put together from fields. Others are typed in words.

use hub_protocol::calendar::Repeat;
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

/// Which days of a month.
#[derive(Clone, PartialEq, Debug)]
pub enum InMonth {
    /// Such as the 1st and the 15th. [`LAST`] is the last day, however long the month is.
    Days(Vec<i8>),
    /// Such as the first and the third Monday. [`LAST`] is the last one.
    Nth(Vec<i8>, Weekday),
}

/// The last day of a month, or the last of its Mondays.
pub const LAST: i8 = -1;

/// A repeat as it stands in the fields.
#[derive(Clone, PartialEq, Debug)]
pub struct Fields {
    pub every: u32,
    pub unit: Unit,
    /// Of a week.
    pub weekdays: Vec<Weekday>,
    /// Of a month, and of each of `months`.
    pub in_month: InMonth,
    /// Of a year.
    pub months: Vec<i8>,
}

const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

fn code(day: Weekday) -> &'static str {
    WEEKDAYS[day.to_monday_zero_offset() as usize]
}

fn weekday(code: &str) -> Option<Weekday> {
    let index = WEEKDAYS.iter().position(|known| *known == code)?;
    Weekday::from_monday_zero_offset(index as i8).ok()
}

/// Such as `1MO,3MO`. Not if they are of different days of the week.
fn read_nth(value: &str) -> Option<InMonth> {
    let mut all = Vec::new();
    let mut of = None;
    for each in value.split(',') {
        let (nth, code) = each.split_at_checked(each.len().checked_sub(2)?)?;
        all.push(nth.parse().ok().filter(|nth| *nth == LAST || (1..=4).contains(nth))?);
        let day = weekday(code)?;
        if *of.get_or_insert(day) != day {
            return None;
        }
    }
    Some(InMonth::Nth(all, of?))
}

fn read_numbers(value: &str, fits: impl Fn(i8) -> bool) -> Option<Vec<i8>> {
    value.split(',').map(|number| number.parse().ok().filter(|number| fits(*number))).collect()
}

/// In order, and the last one last.
fn listed(numbers: &[i8], name: impl Fn(i8) -> String) -> String {
    let mut numbers = numbers.to_vec();
    numbers.sort_unstable_by_key(|number| if *number == LAST { i8::MAX } else { *number });
    numbers.into_iter().map(name).collect::<Vec<_>>().join(",")
}

impl Fields {
    pub fn starting(day: Date) -> Self {
        Self {
            every: 1,
            unit: Unit::Week,
            weekdays: vec![day.weekday()],
            in_month: InMonth::Days(vec![day.day()]),
            months: vec![day.month()],
        }
    }

    /// Nothing if the rule says more than the fields can. What it leaves open follows from the day that it begins on.
    pub fn read(repeat: &Repeat, day: Date) -> Option<Self> {
        let Repeat::Rule { rule } = repeat else { return None };
        let mut fields = Self::starting(day);
        let (mut has_weekdays, mut has_days, mut has_months) = (false, false, false);
        for part in rule.split(';') {
            let (key, value) = part.split_once('=')?;
            match key {
                "FREQ" => fields.unit = *Unit::ALL.iter().find(|unit| unit.rule() == value)?,
                "INTERVAL" => fields.every = value.parse().ok().filter(|every| *every > 0)?,
                "BYDAY" if value.starts_with(|sign: char| sign.is_ascii_digit() || sign == '-') && !has_days => {
                    (fields.in_month, has_days) = (read_nth(value)?, true);
                }
                "BYDAY" => {
                    (fields.weekdays, has_weekdays) = (value.split(',').map(weekday).collect::<Option<_>>()?, true);
                }
                "BYMONTHDAY" if !has_days => {
                    let days = read_numbers(value, |day| day == LAST || (1..=31).contains(&day))?;
                    (fields.in_month, has_days) = (InMonth::Days(days), true);
                }
                "BYMONTH" => {
                    (fields.months, has_months) = (read_numbers(value, |month| (1..=12).contains(&month))?, true);
                }
                _ => return None,
            }
        }
        let fits = match fields.unit {
            Unit::Day => !has_weekdays && !has_days && !has_months,
            Unit::Week => !has_days && !has_months,
            Unit::Month => !has_weekdays && !has_months,
            // The first Monday of a year, without a month, is another one.
            Unit::Year => !has_weekdays && has_days == has_months,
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

    pub fn repeat(&self) -> Repeat {
        let Repeat::Rule { mut rule } = self.distance() else { unreachable!("it is a rule") };
        rule += &match self.unit {
            Unit::Day => String::new(),
            Unit::Week => {
                let days = (0..7).filter_map(|at| Weekday::from_monday_zero_offset(at).ok());
                let days: Vec<_> = days.filter(|day| self.weekdays.contains(day)).map(code).collect();
                format!(";BYDAY={}", days.join(","))
            }
            Unit::Month => self.in_month.rule(),
            Unit::Year => {
                format!(";BYMONTH={}{}", listed(&self.months, |month| month.to_string()), self.in_month.rule())
            }
        };
        Repeat::Rule { rule }
    }

    /// Whether there is any day on which it can be.
    pub fn is_empty(&self) -> bool {
        match self.unit {
            Unit::Day => false,
            Unit::Week => self.weekdays.is_empty(),
            Unit::Month => self.in_month.is_empty(),
            Unit::Year => self.in_month.is_empty() || self.months.is_empty(),
        }
    }
}

impl InMonth {
    fn rule(&self) -> String {
        match self {
            Self::Days(days) => format!(";BYMONTHDAY={}", listed(days, |day| day.to_string())),
            Self::Nth(all, weekday) => {
                format!(";BYDAY={}", listed(all, |nth| format!("{nth}{}", code(*weekday))))
            }
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, Self::Days(all) | Self::Nth(all, _) if all.is_empty())
    }

    /// The same day by its place in the month: the 8th is the second Friday or so.
    pub fn nth(day: Date) -> Self {
        let nth = (day.day() - 1) / 7 + 1;
        Self::Nth(vec![if nth > 4 { LAST } else { nth }], day.weekday())
    }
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
        let friday = date(2026, 12, 25);
        for known in [
            "FREQ=DAILY",
            "FREQ=DAILY;INTERVAL=3",
            "FREQ=WEEKLY;BYDAY=MO",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=FR",
            "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            "FREQ=MONTHLY;BYMONTHDAY=1",
            "FREQ=MONTHLY;BYMONTHDAY=1,15,-1",
            "FREQ=MONTHLY;BYDAY=2TU",
            "FREQ=MONTHLY;INTERVAL=2;BYDAY=1MO,3MO,-1MO",
            "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=24",
            "FREQ=YEARLY;BYMONTH=3,9;BYMONTHDAY=1",
            "FREQ=YEARLY;BYMONTH=5;BYDAY=2SU",
        ] {
            let fields = Fields::read(&rule(known), friday).unwrap_or_else(|| panic!("{known}"));
            assert_eq!(fields.repeat(), rule(known));
            assert!(!fields.is_empty());
        }
        let every =
            Fields { every: 3, weekdays: vec![Weekday::Wednesday, Weekday::Monday], ..Fields::starting(friday) };
        assert_eq!(every.repeat(), rule("FREQ=WEEKLY;INTERVAL=3;BYDAY=MO,WE"));
        // What it doesn't say follows from the day that it begins on.
        for (open, whole) in [
            ("FREQ=WEEKLY", "FREQ=WEEKLY;BYDAY=FR"),
            ("FREQ=MONTHLY", "FREQ=MONTHLY;BYMONTHDAY=25"),
            ("FREQ=YEARLY", "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=25"),
        ] {
            assert_eq!(Fields::read(&rule(open), friday).map(|fields| fields.repeat()), Some(rule(whole)));
        }
    }

    #[test]
    fn what_the_fields_cannot_say_is_left_to_words() {
        let friday = date(2026, 12, 25);
        for more in [
            "FREQ=DAILY;COUNT=3",
            "FREQ=DAILY;BYMONTH=6",
            "FREQ=YEARLY;BYDAY=20MO",
            "FREQ=YEARLY;BYDAY=1MO",
            "FREQ=MONTHLY;BYDAY=1MO,2TU",
            "FREQ=MONTHLY;BYDAY=MO",
            "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
            "FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1",
        ] {
            assert_eq!(Fields::read(&rule(more), friday), None, "{more}");
        }
    }

    #[test]
    fn every_rule_from_the_fields_has_words() {
        let day = date(2026, 12, 25);
        let when = hub_protocol::calendar::When::Days { first: day, last: day };
        for (text, words) in [
            ("FREQ=MONTHLY;BYMONTHDAY=-1", "Every month on the last day"),
            ("FREQ=MONTHLY;BYMONTHDAY=1,15", "Every month on the 1st and 15th"),
            ("FREQ=MONTHLY;BYDAY=1MO,3MO", "Every month on the 1st Monday and the 3rd Monday"),
            ("FREQ=YEARLY;BYMONTH=3,9;BYMONTHDAY=1", "Every year in March and September on the 1st day of the month"),
            ("FREQ=YEARLY;BYMONTH=5;BYDAY=2SU", "Every year on the 2nd Sunday of May"),
        ] {
            assert_eq!(crate::describe(&when, &rule(text)), words, "{text}");
        }
    }

    #[test]
    fn a_day_has_a_place_in_its_month() {
        assert_eq!(InMonth::nth(date(2026, 12, 25)), InMonth::Nth(vec![4], Weekday::Friday));
        assert_eq!(InMonth::nth(date(2026, 12, 31)), InMonth::Nth(vec![LAST], Weekday::Thursday));
    }
}
