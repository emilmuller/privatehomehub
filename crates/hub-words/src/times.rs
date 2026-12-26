use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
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

    /// Such as `Friday 25 December at 14:05`. Always a day and a time, because people plan with it.
    pub fn planned(&self, at: DateTime) -> String {
        format!("{} at {}", at.strftime("%A %-d %B"), self.time(at.time()))
    }

    /// Such as `25 December 2026, 14:05`, for whoever wants to know exactly.
    pub fn exactly(&self, at: DateTime) -> String {
        format!("{}, {}", at.strftime("%-d %B %Y"), self.time(at.time()))
    }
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
        assert_eq!(at("2026-12-21T23:59"), "on 21 December at 23:59");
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
    fn days_have_the_name_people_use() {
        let today = date(2026, 12, 22);
        let said = [today, date(2026, 12, 21), date(2026, 12, 18), date(2026, 12, 5), date(2025, 6, 1)];
        let names = said.map(|day| day_name(day, today));
        assert_eq!(names, ["Today", "Yesterday", "Friday", "Saturday 5 December", "1 June 2025"]);
    }
}
