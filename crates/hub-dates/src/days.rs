use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use hub_protocol::calendar::{Anchor, Church, CulturalCalendar, DayRule, MonthDay, MoonPhase, Shift};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, date},
    tz::TimeZone,
};
use occur::{
    builder::MonthId,
    spec::calendar::{Calendar, CalendarProvider},
};
use occur_icu::IcuCalendars;

use crate::{DateError, Result, sky, time_zone};

/// Shifts can move a day at most this far in total. Keeps the search for a day within the neighbouring years.
const FARTHEST_SHIFT: i32 = 300;

/// One day a rule lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RuleDay {
    pub day: Date,
    /// The exact moment, if the rule is about one and nothing moved the day away from it.
    pub moment: Option<Timestamp>,
}

/// Calendars take a moment to prepare, so they are made once.
pub(crate) static CALENDARS: LazyLock<Arc<IcuCalendars>> = LazyLock::new(|| Arc::new(IcuCalendars::new()));

fn calendar(which: CulturalCalendar) -> Arc<dyn Calendar> {
    static READY: LazyLock<HashMap<CulturalCalendar, Arc<dyn Calendar>>> = LazyLock::new(|| {
        use CulturalCalendar::*;
        [Chinese, Korean, Hebrew, Islamic, Persian, Indian, Ethiopian, Coptic]
            .into_iter()
            .filter_map(|which| Some((which, CALENDARS.calendar(cldr_name(which))?)))
            .collect()
    });
    READY.get(&which).cloned().unwrap_or_else(|| Arc::new(occur::spec::calendar::Gregorian))
}

/// What the Unicode project calls it, which is also its name in `RSCALE`.
fn cldr_name(which: CulturalCalendar) -> &'static str {
    match which {
        CulturalCalendar::Chinese => "chinese",
        CulturalCalendar::Korean => "dangi",
        CulturalCalendar::Hebrew => "hebrew",
        CulturalCalendar::Islamic => "islamic-umalqura",
        CulturalCalendar::Persian => "persian",
        CulturalCalendar::Indian => "indian",
        CulturalCalendar::Ethiopian => "ethiopic",
        CulturalCalendar::Coptic => "coptic",
    }
}

/// Makes sure a rule that comes from outside can be worked out.
pub fn check_rule(rule: &DayRule) -> Result<()> {
    let wrong = |what: &str| Err(DateError::Repeat(what.into()));
    let valid_date = |month: i8, day: i8| Date::new(2024, month, day).is_ok();
    match &rule.anchor {
        Anchor::Date { month, day } if !valid_date(*month, *day) => return wrong("there is no such date"),
        Anchor::Moon { from: Some(MonthDay { month, day }), .. } if !valid_date(*month, *day) => {
            return wrong("there is no such date");
        }
        Anchor::Moon { time_zone: Some(zone), .. } | Anchor::Sun { time_zone: Some(zone), .. } => {
            time_zone(zone)?;
        }
        Anchor::Cultural { calendar: which, month, day } => {
            let calendar = calendar(*which);
            let month = MonthId::parse(month).filter(|m| m.num() <= calendar.max_month());
            let month = month.filter(|m| !m.is_leap() || calendar.leap_month_possible(m.num()));
            if month.is_none() || *day == 0 || day.unsigned_abs() > calendar.max_days_in_month() {
                return wrong("there is no such date in that calendar");
            }
        }
        _ => {}
    }
    let farthest = rule.shifts.iter().map(|shift| match shift {
        Shift::Days { days } | Shift::IfWeekday { days, .. } => days.unsigned_abs(),
        Shift::Weekday { .. } => 7,
    });
    if farthest.fold(0u32, u32::saturating_add) > FARTHEST_SHIFT as u32 {
        return wrong("it moves too far away from its anchor");
    }
    Ok(())
}

/// The days a rule lands on from `from` up to but not including `to`, in order. `zone` is where whoever asks lives:
/// a full moon late in the evening here is already tomorrow's further east.
pub fn rule_days(rule: &DayRule, from: Date, to: Date, zone: &TimeZone) -> Vec<RuleDay> {
    let mut found = Vec::new();
    // Dates outside these years are not useful in a calendar and would only make the sums less exact.
    for year in (from.year() - 1).max(1600)..=(to.year() + 1).min(2600) {
        for start in anchors(&rule.anchor, year, zone) {
            if let Some(day) = rule.shifts.iter().try_fold(start.day, shift) {
                found.push(RuleDay { day, moment: start.moment.filter(|_| day == start.day) });
            }
        }
    }
    found.retain(|found| found.day >= from && found.day < to);
    found.sort_unstable();
    found.dedup_by_key(|found| found.day);
    found
}

fn shift(day: Date, step: &Shift) -> Option<Date> {
    match *step {
        Shift::Days { days } => day.checked_add(days.days()).ok(),
        Shift::IfWeekday { weekday, days } if day.weekday() == weekday => day.checked_add(days.days()).ok(),
        Shift::IfWeekday { .. } => Some(day),
        Shift::Weekday { weekday, before, strictly } => {
            if !strictly && day.weekday() == weekday {
                Some(day)
            } else {
                day.nth_weekday(if before { -1 } else { 1 }, weekday).ok()
            }
        }
    }
}

fn anchors(anchor: &Anchor, year: i16, zone: &TimeZone) -> Vec<RuleDay> {
    let on = |day: Option<Date>| day.map(|day| RuleDay { day, moment: None }).into_iter().collect();
    // A zone that does not exist was refused when the rule was saved. If it disappeared since, the viewer's is close.
    let own_zone = |name: &Option<String>| name.as_ref().and_then(|name| time_zone(name).ok()).unwrap_or(zone.clone());
    let at =
        |moment: Timestamp, zone: &TimeZone| RuleDay { day: zone.to_datetime(moment).date(), moment: Some(moment) };
    match anchor {
        Anchor::Date { month, day } => on(Date::new(year, *month, *day).ok()),
        Anchor::Easter { church } => on(easter(year, *church)),
        Anchor::Cultural { calendar: which, month, day } => cultural(&*calendar(*which), year, month, *day),
        Anchor::Moon { phase, from, time_zone } => {
            let zone = own_zone(time_zone);
            let days = moon_days(year, *phase, &zone);
            match from {
                None => days.into_iter().filter(|found| found.day.year() == year).collect(),
                Some(MonthDay { month, day }) => {
                    let Ok(earliest) = Date::new(year, *month, *day) else { return vec![] };
                    days.into_iter().find(|found| found.day >= earliest).into_iter().collect()
                }
            }
        }
        Anchor::Sun { turn, time_zone } => {
            sky::sun_turn(year, *turn).map(|moment| at(moment, &own_zone(time_zone))).into_iter().collect()
        }
        Anchor::ClockChange { forward } => clock_changes(year, *forward, zone),
    }
}

fn moon_days(year: i16, phase: MoonPhase, zone: &TimeZone) -> Vec<RuleDay> {
    sky::moon_phases(year, phase)
        .into_iter()
        .map(|moment| RuleDay { day: zone.to_datetime(moment).date(), moment: Some(moment) })
        .collect()
}

/// Easter Sunday, with the methods of Butcher for the western and Meeus for the eastern churches.
fn easter(year: i16, church: Church) -> Option<Date> {
    let y = i32::from(year);
    match church {
        Church::Western => {
            let (a, b, c) = (y % 19, y / 100, y % 100);
            let g = (8 * b + 13) / 25;
            let h = (19 * a + b - b / 4 - g + 15) % 30;
            let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
            let m = (a + 11 * h + 22 * l) / 451;
            let sum = h + l - 7 * m + 114;
            Date::new(year, (sum / 31) as i8, (sum % 31 + 1) as i8).ok()
        }
        Church::Orthodox => {
            let (a, b, c) = (y % 4, y % 7, y % 19);
            let d = (19 * c + 15) % 30;
            let e = (2 * a + 4 * b - d + 34) % 7;
            let sum = d + e + 114;
            // That is a date in the old Julian calendar, which falls further behind every century.
            let behind = y / 100 - y / 400 - 2;
            let julian = Date::new(year, (sum / 31) as i8, (sum % 31 + 1) as i8).ok()?;
            julian.checked_add(behind.days()).ok()
        }
    }
}

/// Every time a date of another calendar falls into a year of ours. In the Islamic calendar that can be twice.
fn cultural(calendar: &dyn Calendar, year: i16, month: &str, day: i8) -> Vec<RuleDay> {
    let epoch = date(1970, 1, 1);
    let days_since = |day: Date| i64::from((day - epoch).get_days());
    let Some(month) = MonthId::parse(month) else { return vec![] };
    let years = [date(year, 1, 1), date(year, 12, 31)].map(|day| calendar.date_from_days(days_since(day)));
    let [Ok(first), Ok(last)] = years else { return vec![] };
    (first.year..=last.year)
        .filter_map(|year| {
            let length = calendar.days_in_month(year, month).ok()??;
            let day = if day > 0 { day as u8 } else { length.checked_sub(day.unsigned_abs())? + 1 };
            let days = calendar.to_days(year, month, day).ok()??;
            epoch.checked_add(days.days()).ok()
        })
        .filter(|day| day.year() == year)
        .map(|day| RuleDay { day, moment: None })
        .collect()
}

fn clock_changes(year: i16, forward: bool, zone: &TimeZone) -> Vec<RuleDay> {
    let Ok(start) = zone.to_timestamp(date(year, 1, 1).at(0, 0, 0, 0)) else { return vec![] };
    let mut before = zone.to_offset(start);
    let mut found = Vec::new();
    for change in zone.following(start) {
        let day = zone.to_datetime(change.timestamp()).date();
        if day.year() > year {
            break;
        }
        let after = change.offset();
        if after != before && (after > before) == forward {
            found.push(RuleDay { day, moment: Some(change.timestamp()) });
        }
        before = after;
    }
    found
}
