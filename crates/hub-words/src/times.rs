use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::{Date, DateTime, Time},
};

use crate::Region;

/// Such as `Today`, `Tuesday`, `Tuesday 4 March` or `4 March 2025`, for what is over.
pub fn day_name(day: Date, today: Date) -> String {
    if day == today {
        "Today".into()
    } else if day == today.saturating_sub(1.day()) {
        "Yesterday".into()
    } else if day < today && day > today.saturating_sub(7.days()) {
        day.strftime("%A").to_string()
    } else if day.year() == today.year() {
        day.strftime("%A %-d %B").to_string()
    } else {
        day.strftime("%-d %B %Y").to_string()
    }
}

/// Such as `Today`, `Tomorrow`, `Friday 25 December` or `Friday 25 December 2028`, for what people plan. The day is always
/// there, because a weekday alone does not say which week.
pub fn planned_day(day: Date, today: Date) -> String {
    match (day - today).get_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ if day.year() == today.year() || (day - today).get_days().abs() < 120 => {
            day.strftime("%A %-d %B").to_string()
        }
        _ => day.strftime("%A %-d %B %Y").to_string(),
    }
}

/// How much something that has a last day presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Late,
    Soon,
    Later,
}

/// By when somebody has to do something.
pub fn due(due: Date, today: Date) -> (String, Urgency) {
    match (due - today).get_days() {
        ..=-1 => ("Overdue".into(), Urgency::Late),
        0 => ("Due today".into(), Urgency::Soon),
        1 => ("Due tomorrow".into(), Urgency::Soon),
        days => {
            let urgency = if days < 4 { Urgency::Soon } else { Urgency::Later };
            (format!("Due {}", planned_day(due, today)), urgency)
        }
    }
}

/// A moment that people often mean, such as this weekend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub name: &'static str,
    pub at: DateTime,
}

/// `now` says what time it is for whoever reads it, and in which time zone they are.
impl Region {
    /// When something happened, the way people say it.
    pub fn ago(&self, moment: Timestamp, now: &ZonedDateTime) -> String {
        let then = moment.to_zoned_datetime(now.time_zone().clone());
        let minutes = (now.timestamp().as_second() - moment.as_second()) / 60;
        let time = self.time(then.time());
        match minutes {
            ..1 => "just now".into(),
            1 => "a minute ago".into(),
            2..60 => format!("{minutes} minutes ago"),
            _ if then.date() == now.date() => format!("today at {time}"),
            _ if now.date().yesterday().is_ok_and(|yesterday| yesterday == then.date()) => {
                format!("yesterday at {time}")
            }
            _ if then.year() == now.year() => format!("{} at {time}", then.strftime("%-d %B")),
            _ => then.strftime("%-d %B %Y").to_string(),
        }
    }

    /// The same for something that stays on the screen, where “a minute ago” would soon be wrong.
    pub fn at(&self, moment: Timestamp, now: &ZonedDateTime) -> String {
        let then = moment.to_zoned_datetime(now.time_zone().clone());
        let time = self.time(then.time());
        match () {
            () if then.date() == now.date() => format!("at {time}"),
            () if now.date().yesterday().is_ok_and(|yesterday| yesterday == then.date()) => {
                format!("yesterday at {time}")
            }
            () if then.year() == now.year() => format!("{} at {time}", then.strftime("on %-d %B")),
            () => then.strftime("on %-d %B %Y").to_string(),
        }
    }

    /// When something was, as short as it can be, for lists: `14:05`, `Yesterday`, `Tue`, `4 Mar` or `4 Mar 2025`.
    pub fn shortly(&self, moment: Timestamp, now: &ZonedDateTime) -> String {
        let then = moment.to_zoned_datetime(now.time_zone().clone());
        let (day, today) = (then.date(), now.date());
        if day == today {
            self.time(then.time())
        } else if day == today.saturating_sub(1.day()) {
            "Yesterday".into()
        } else if day > today.saturating_sub(7.days()) {
            day.strftime("%a").to_string()
        } else if day.year() == today.year() {
            day.strftime("%-d %b").to_string()
        } else {
            day.strftime("%-d %b %Y").to_string()
        }
    }

    /// When something will be, as short as it can be: `Today 18:00`, `Tomorrow 08:00`, `Sat 09:00` or `3 Mar 08:00`.
    pub fn ahead(&self, at: DateTime, now: DateTime) -> String {
        let (day, today) = (at.date(), now.date());
        let time = self.time(at.time());
        if day == today {
            format!("Today {time}")
        } else if day == today.saturating_add(1.day()) {
            format!("Tomorrow {time}")
        } else if day > today && day < today.saturating_add(7.days()) {
            format!("{} {time}", day.strftime("%a"))
        } else if day.year() == today.year() {
            format!("{} {time}", day.strftime("%-d %b"))
        } else {
            format!("{} {time}", day.strftime("%-d %b %Y"))
        }
    }

    /// The same in the middle of a sentence, such as `tomorrow 08:00`.
    pub fn until(&self, moment: Timestamp, now: &ZonedDateTime) -> String {
        let at = moment.to_zoned_datetime(now.time_zone().clone()).datetime();
        self.ahead(at, now.datetime()).replacen("Today", "today", 1).replacen("Tomorrow", "tomorrow", 1)
    }

    /// Such as `Friday 25 December at 14:05`. Always a day and a time, because people plan with it.
    pub fn planned(&self, at: DateTime) -> String {
        format!("{} at {}", at.strftime("%A %-d %B"), self.time(at.time()))
    }

    /// Such as `25 December 2026, 14:05`, for whoever wants to know exactly.
    pub fn exactly(&self, at: DateTime) -> String {
        format!("{}, {}", at.strftime("%-d %B %Y"), self.time(at.time()))
    }
}

/// What somebody has typed: `18:30`, `7.05`, `8` and `6:30 pm`.
pub fn read_time(text: &str) -> Option<Time> {
    let text = text.trim().to_lowercase().replace('.', ":").replace("a:m:", "am").replace("p:m:", "pm");
    let half = [("am", 0), ("pm", 12)];
    let half = half.into_iter().find_map(|(name, hours)| Some((text.strip_suffix(name)?.trim_end(), hours)));
    let (clock, later) = half.map_or((text.as_str(), None), |(clock, hours)| (clock, Some(hours)));
    let (hour, rest) = clock.split_once(':').unwrap_or((clock, "0"));
    let hour: i8 = hour.trim().parse().ok()?;
    let hour = match later {
        None => hour,
        Some(later) => (1..=12).contains(&hour).then_some(hour % 12 + later)?,
    };
    let minutes = rest.split(':').next()?;
    Time::new(hour, minutes.trim().parse().ok()?, 0, 0).ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    const HOME: &str = "[Europe/Oslo]";

    fn now() -> ZonedDateTime {
        format!("2026-12-22T21:40{HOME}").parse().unwrap()
    }

    fn moment(at: &str) -> Timestamp {
        format!("{at}{HOME}").parse::<ZonedDateTime>().unwrap().timestamp()
    }

    #[test]
    fn time_reads_like_people_talk() {
        let region = Region::from_locale("nb-NO");
        let ago = |then| region.ago(moment(then), &now());
        assert_eq!(ago("2026-12-22T21:39:40"), "just now");
        assert_eq!(ago("2026-12-22T21:35"), "5 minutes ago");
        assert_eq!(ago("2026-12-22T08:05"), "today at 08:05");
        assert_eq!(ago("2026-12-21T23:59"), "yesterday at 23:59");
        assert_eq!(ago("2026-12-05T09:00"), "5 December at 09:00");
        assert_eq!(ago("2025-06-01T09:00"), "1 June 2025");
        let at = |then| region.at(moment(then), &now());
        assert_eq!(at("2026-12-22T21:35"), "at 21:35");
        assert_eq!(at("2026-12-21T23:59"), "yesterday at 23:59");
        assert_eq!(at("2026-12-05T09:00"), "on 5 December at 09:00");
        assert_eq!(at("2025-06-01T09:00"), "on 1 June 2025");
        let shortly = |then| region.shortly(moment(then), &now());
        let all = ["2026-12-22T08:05", "2026-12-21T23:59", "2026-12-18T09:00", "2026-12-05T09:00", "2025-06-01T09:00"];
        assert_eq!(all.map(shortly), ["08:05", "Yesterday", "Fri", "5 Dec", "1 Jun 2025"]);
    }

    #[test]
    fn everybody_reads_it_on_their_own_clock() {
        let america = Region::from_locale("en-US");
        assert_eq!(america.ago(moment("2026-12-22T14:05"), &now()), "today at 2:05 pm");
        assert_eq!(america.shortly(moment("2026-12-22T14:00"), &now()), "2 pm");
        let party = date(2026, 12, 25).at(14, 5, 0, 0);
        assert_eq!(america.planned(party), "Friday 25 December at 2:05 pm");
        assert_eq!(Region::from_locale("da-DK").exactly(party), "25 December 2026, 14:05");
    }

    #[test]
    fn what_is_still_to_come_says_when_in_a_few_words() {
        let (region, now) = (Region::from_locale("nb-NO"), now());
        let ahead = |day: Date| region.ahead(day.at(8, 0, 0, 0), now.datetime());
        let days = [date(2026, 12, 23), date(2026, 12, 26), date(2026, 12, 30), date(2027, 3, 3)];
        assert_eq!(days.map(ahead), ["Tomorrow 08:00", "Sat 08:00", "30 Dec 08:00", "3 Mar 2027 08:00"]);
        assert_eq!(region.until(moment("2026-12-22T23:00"), &now), "today 23:00");
        assert_eq!(planned_day(date(2027, 1, 4), now.date()), "Monday 4 January");
        assert_eq!(planned_day(date(2028, 1, 4), now.date()), "Tuesday 4 January 2028");
    }

    #[test]
    fn what_is_due_soon_stands_out() {
        let today = date(2027, 1, 12);
        let said = |days: i32| due(today.checked_add(jiff::Span::new().days(days)).unwrap(), today);
        assert_eq!(said(-3), ("Overdue".into(), Urgency::Late));
        assert_eq!(said(0), ("Due today".into(), Urgency::Soon));
        assert_eq!(said(1), ("Due tomorrow".into(), Urgency::Soon));
        assert_eq!(said(2), ("Due Thursday 14 January".into(), Urgency::Soon));
        assert_eq!(said(9), ("Due Thursday 21 January".into(), Urgency::Later));
    }

    #[test]
    fn days_have_the_name_people_use() {
        let today = date(2026, 12, 22);
        let said = [today, date(2026, 12, 21), date(2026, 12, 18), date(2026, 12, 5), date(2025, 6, 1)];
        let names = said.map(|day| day_name(day, today));
        assert_eq!(names, ["Today", "Yesterday", "Friday", "Saturday 5 December", "1 June 2025"]);
    }

    #[test]
    fn a_typed_time_is_understood() {
        for (text, hour, minute) in [
            ("18:30", 18, 30),
            ("8", 8, 0),
            ("7.05", 7, 5),
            ("18:30:00", 18, 30),
            ("6:30 PM", 18, 30),
            ("12 a.m.", 0, 0),
            ("12pm", 12, 0),
        ] {
            assert_eq!(read_time(text), Some(Time::constant(hour, minute, 0, 0)), "{text}");
        }
        for text in ["soon", "25:00", "18 pm"] {
            assert_eq!(read_time(text), None, "{text}");
        }
    }
}
