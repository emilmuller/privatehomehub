//! Moments that people often mean: when an email comes back or goes out, until when there should be an answer, and how
//! long a note stays on the wall. `now` is what the clocks show where the person is.

use hub_words::Moment;
use jiff::{
    ToSpan,
    civil::{Date, DateTime, Weekday},
};

fn next(day: Date, weekday: Weekday) -> Date {
    day.series(1.day()).skip(1).find(|day| day.weekday() == weekday).unwrap_or(day)
}

/// When a conversation could come back.
pub fn to_come_back(now: DateTime) -> Vec<Moment> {
    let today = now.date();
    let mut moments = vec![];
    // Who is awake at night means the day that begins with the next morning.
    if now.hour() < 5 {
        moments.push(Moment { name: "This morning", at: today.at(8, 0, 0, 0) });
    }
    if (5..19).contains(&now.hour()) {
        let hour = if now.minute() < 30 { now.hour() + 3 } else { now.hour() + 4 };
        moments.push(Moment { name: "Later today", at: today.at(hour, 0, 0, 0) });
    }
    let tomorrow = today.saturating_add(1.day());
    moments.push(Moment { name: "Tomorrow", at: tomorrow.at(8, 0, 0, 0) });
    let saturday = next(today, Weekday::Saturday);
    let is_weekend = matches!(today.weekday(), Weekday::Saturday | Weekday::Sunday);
    if !is_weekend && saturday != tomorrow {
        moments.push(Moment { name: "This weekend", at: saturday.at(9, 0, 0, 0) });
    }
    let monday = next(today, Weekday::Monday);
    if monday != tomorrow {
        moments.push(Moment { name: "Next week", at: monday.at(8, 0, 0, 0) });
    }
    moments.push(Moment { name: "In a month", at: today.saturating_add(1.month()).at(8, 0, 0, 0) });
    moments
}

/// When a mail could go out.
pub fn to_send(now: DateTime) -> Vec<Moment> {
    let today = now.date();
    let tomorrow = today.saturating_add(1.day());
    let monday = next(today, Weekday::Monday);
    let mut moments = vec![];
    match now.hour() {
        ..7 => moments.push(Moment { name: "This morning", at: today.at(8, 0, 0, 0) }),
        7..12 => moments.push(Moment { name: "This afternoon", at: today.at(13, 0, 0, 0) }),
        _ => {}
    }
    moments.push(Moment { name: "Tomorrow morning", at: tomorrow.at(8, 0, 0, 0) });
    moments.push(Moment { name: "Tomorrow afternoon", at: tomorrow.at(13, 0, 0, 0) });
    if monday != tomorrow {
        moments.push(Moment { name: "Monday morning", at: monday.at(8, 0, 0, 0) });
    }
    moments
}

/// Until when somebody should have answered a mail that leaves at `sent`.
pub fn to_hear_back(sent: DateTime) -> Vec<Moment> {
    [("In 1 day", 1), ("In 3 days", 3), ("In 1 week", 7), ("In 2 weeks", 14)]
        .map(|(name, days)| Moment { name, at: sent.date().saturating_add(days.days()).at(8, 0, 0, 0) })
        .into()
}

/// Until when a note stays on the wall. A day ends a minute before midnight, so that it says the right day.
pub fn to_be_removed(now: DateTime) -> Vec<Moment> {
    let today = now.date();
    let in_hours = |hours: i64| {
        let at = now.saturating_add(hours.hours());
        // On the next five minutes, as people would say it.
        let odd = i64::from(at.minute() % 5);
        let at = at.date().at(at.hour(), at.minute(), 0, 0);
        if odd == 0 { at } else { at.saturating_add((5 - odd).minutes()) }
    };
    let end_of = |days: i64| today.saturating_add(days.days()).at(23, 59, 0, 0);
    let mut moments = vec![
        Moment { name: "In 1 hour", at: in_hours(1) },
        Moment { name: "In 3 hours", at: in_hours(3) },
        Moment { name: "Tonight", at: end_of(0) },
        Moment { name: "Tomorrow night", at: end_of(1) },
        Moment { name: "In a week", at: end_of(7) },
    ];
    // Late in the evening, tonight is sooner than the others.
    moments.retain(|moment| moment.name != "Tonight" || in_hours(3) < moment.at);
    moments
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn names(moments: &[Moment]) -> Vec<&'static str> {
        moments.iter().map(|moment| moment.name).collect()
    }

    #[test]
    fn moments_fit_the_time_of_the_week() {
        // A Wednesday.
        let day = date(2026, 12, 23);
        let morning = to_come_back(day.at(9, 40, 0, 0));
        assert_eq!(names(&morning), ["Later today", "Tomorrow", "This weekend", "Next week", "In a month"]);
        assert_eq!(morning[0].at, day.at(13, 0, 0, 0));
        assert_eq!(morning[2].at, date(2026, 12, 26).at(9, 0, 0, 0));
        assert_eq!(names(&to_come_back(day.at(22, 0, 0, 0)))[0], "Tomorrow");
        assert_eq!(names(&to_come_back(day.at(1, 0, 0, 0)))[0], "This morning");
        // On Friday, tomorrow is the weekend, and on Sunday tomorrow is the next week.
        assert_eq!(names(&to_come_back(date(2026, 12, 25).at(20, 0, 0, 0))), ["Tomorrow", "Next week", "In a month"]);
        assert_eq!(names(&to_come_back(date(2026, 12, 27).at(20, 0, 0, 0))), ["Tomorrow", "In a month"]);
        for hour in 0..24 {
            let now = day.at(hour, 59, 0, 0);
            assert!(to_come_back(now).iter().chain(&to_send(now)).all(|moment| moment.at > now), "{hour}");
        }
    }

    #[test]
    fn a_note_is_always_removed_later() {
        let day = date(2026, 12, 26);
        for hour in 0..24 {
            let now = day.at(hour, 58, 0, 0);
            let moments = to_be_removed(now);
            assert!(moments[0].at > now && moments.is_sorted_by_key(|moment| moment.at), "{hour}");
        }
        assert_eq!(to_be_removed(day.at(14, 21, 0, 0))[0].at, day.at(15, 25, 0, 0));
        assert!(to_be_removed(day.at(22, 0, 0, 0)).iter().all(|moment| moment.name != "Tonight"));
    }
}
