use hub_protocol::calendar::{Anchor, Church, CulturalCalendar, DayRule, MoonPhase, Repeat, Shift, SunTurn, When};
use jiff::civil::{Date, Weekday};
use say_when::{Day, Locale};

use crate::{
    catalogue,
    repeat::{parse, part, with_part, without_part},
};

/// How an event repeats, in words, such as `Every 2 weeks on Tuesday` or `Every year, 2 days before Easter Sunday`.
pub fn describe(when: &When, repeat: &Repeat) -> String {
    describe_from(Some(when.start().date()), repeat)
}

/// What a rule says that nobody can read.
pub(crate) const UNREADABLE: &str = "Repeats";

/// The same for whoever may not know when it begins. A rule such as `FREQ=WEEKLY` leaves its weekday to that day, and then
/// it is only `Every week`.
pub(crate) fn describe_from(first: Option<Date>, repeat: &Repeat) -> String {
    match repeat {
        Repeat::Rule { rule } => rule_in_words(rule, first),
        Repeat::Days { days, until } => {
            let text = days_in_words(days);
            match until {
                Some(until) => format!("{text}, until {}", until.strftime("%-d %B %Y")),
                None => text,
            }
        }
    }
}

fn rule_in_words(rule: &str, first: Option<Date>) -> String {
    // The end can have a time, which nobody wants to read.
    let short = match part(rule, "UNTIL").and_then(|until| until.get(..8)) {
        Some(day) => with_part(&without_part(rule, "UNTIL"), "UNTIL", day),
        None => rule.to_owned(),
    };
    let has_its_days = ["BYDAY", "BYMONTHDAY", "BYYEARDAY"].iter().any(|days| part(rule, days).is_some());
    // Any day will do for a rule that does not look at it.
    let first = first.or_else(|| has_its_days.then(|| Date::new(2024, 1, 1).ok()).flatten());
    if let (None, Some(known), Some(day)) =
        (part(rule, "RSCALE"), say_when::Rule::parse(&short), first.and_then(to_day))
    {
        return known.describe(day, None, Locale::Uk);
    }
    let text = parse(&short).map_or_else(|_| UNREADABLE.into(), |rule| rule.to_text());
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn to_day(day: Date) -> Option<Day> {
    Day::new(day.year().into(), day.month() as u32, day.day() as u32)
}

/// Uses the name of the day if it has one, and otherwise the part that has one.
fn days_in_words(rule: &DayRule) -> String {
    if let Some(known) = known(rule) {
        return format!("Every {known}");
    }
    let mut text = String::new();
    let mut rest = rule.clone();
    // Shifts apply from first to last, so in English the last one comes first.
    while let Some(shift) = rest.shifts.pop() {
        text += &shift_in_words(&shift);
        if let Some(known) = known(&rest) {
            return format!("Every year, {text}{known}");
        }
    }
    text += &anchor_in_words(&rest.anchor);
    format!("Every year, {text}")
}

fn known(rule: &DayRule) -> Option<&'static str> {
    let known = catalogue::all().iter().find(|known| known.rule == *rule)?.name();
    Some(match &rule.anchor {
        Anchor::Moon { from: None, .. } => match known {
            "Full moon" => "full moon",
            "New moon" => "new moon",
            other => other,
        },
        _ => known,
    })
}

fn shift_in_words(shift: &Shift) -> String {
    match shift {
        Shift::Days { days } => {
            let (count, direction) = (days.unsigned_abs(), if *days < 0 { "before" } else { "after" });
            match count {
                0 => String::new(),
                1 => format!("the day {direction} "),
                count if count % 7 == 0 && count > 7 => format!("{} weeks {direction} ", count / 7),
                7 => format!("a week {direction} "),
                count => format!("{count} days {direction} "),
            }
        }
        Shift::Weekday { weekday, before, strictly } => {
            let edge = if *strictly { "" } else { "on or " };
            format!("the {} {edge}{} ", weekday_name(*weekday), if *before { "before" } else { "after" })
        }
        Shift::IfWeekday { weekday, days } => {
            let by = days.unsigned_abs();
            let unit = if by == 1 { "day" } else { "days" };
            let direction = if *days < 0 { "earlier" } else { "later" };
            format!("{by} {unit} {direction} if on a {}, ", weekday_name(*weekday))
        }
    }
}

fn anchor_in_words(anchor: &Anchor) -> String {
    match anchor {
        Anchor::Date { month, day } => {
            let day = Date::new(2024, *month, *day).map(|day| day.strftime("%-d %B").to_string());
            day.unwrap_or_default()
        }
        Anchor::Easter { church: Church::Western } => "Easter Sunday".into(),
        Anchor::Easter { church: Church::Orthodox } => "Orthodox Easter".into(),
        Anchor::Cultural { calendar, month, day } => {
            let calendar = match calendar {
                CulturalCalendar::Chinese => "Chinese",
                CulturalCalendar::Korean => "Korean",
                CulturalCalendar::Hebrew => "Hebrew",
                CulturalCalendar::Islamic => "Islamic",
                CulturalCalendar::Persian => "Persian",
                CulturalCalendar::Indian => "Indian",
                CulturalCalendar::Ethiopian => "Ethiopian",
                CulturalCalendar::Coptic => "Coptic",
            };
            let day = match day {
                -1 => "the last day".into(),
                day if *day < 0 => format!("day {} from the end", day.unsigned_abs()),
                day => format!("day {day}"),
            };
            match month.trim_end_matches(['L', 'l']) {
                number if number != month => format!("{day} of leap month {number} in the {calendar} calendar"),
                number => format!("{day} of month {number} in the {calendar} calendar"),
            }
        }
        Anchor::Moon { phase, from, .. } => {
            let phase = match phase {
                MoonPhase::New => "new moon",
                MoonPhase::FirstQuarter => "first quarter moon",
                MoonPhase::Full => "full moon",
                MoonPhase::LastQuarter => "last quarter moon",
            };
            let from = from.and_then(|from| Date::new(2024, from.month, from.day).ok());
            match from {
                Some(from) => format!("the first {phase} from {}", from.strftime("%-d %B")),
                None => format!("each {phase}"),
            }
        }
        Anchor::Sun { turn, .. } => match turn {
            SunTurn::MarchEquinox => "the March equinox",
            SunTurn::JuneSolstice => "the June solstice",
            SunTurn::SeptemberEquinox => "the September equinox",
            SunTurn::DecemberSolstice => "the December solstice",
        }
        .into(),
        Anchor::ClockChange { forward: true } => "the day clocks go forward".into(),
        Anchor::ClockChange { forward: false } => "the day clocks go back".into(),
    }
}

/// In English, for people.
pub fn weekday_name(day: Weekday) -> &'static str {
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
