//! Which days are on the page, and what is shown on them.

use std::collections::HashSet;

use hub_protocol::{WallPhoto, calendar::*};
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};
use uuid::Uuid;

use super::{days, month_weeks, span, week_start};

/// How much of the time around a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    Day,
    Week,
    #[default]
    Month,
    Agenda,
    /// A day with a row for everyone.
    Family,
}

impl View {
    pub const ALL: [Self; 5] = [Self::Day, Self::Week, Self::Month, Self::Agenda, Self::Family];
    /// What they are called, in the same order.
    pub const NAMES: [&'static str; 5] = ["Day", "Week", "Month", "Agenda", "Family"];

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    /// The first day that is shown around this one, and the first after it that is not. Weeks begin with `first`.
    pub fn range(self, day: Date, first: Weekday) -> (Date, Date) {
        let after = |day: Date, days: i32| day.saturating_add(days.days());
        match self {
            Self::Day | Self::Family => (day, after(day, 1)),
            Self::Week => {
                let start = week_start(day, first);
                (start, after(start, 7))
            }
            Self::Month => {
                let weeks = month_weeks(day, first);
                (weeks[0], after(weeks[weeks.len() - 1], 7))
            }
            Self::Agenda => (day, after(day, 42)),
        }
    }

    /// The day to look at after going on by so many pages, or back.
    pub fn turned(self, day: Date, by: i32) -> Date {
        match self {
            Self::Day | Self::Family => day.saturating_add(by.days()),
            Self::Week => day.saturating_add((by * 7).days()),
            Self::Month => day.first_of_month().saturating_add(by.months()),
            Self::Agenda => day.saturating_add((by * 28).days()),
        }
    }

    /// What stands above the days: the important part, and the rest, such as `December` and `2026`.
    pub fn heading(self, day: Date, first: Weekday) -> (String, String) {
        let said = |how: &str| day.strftime(how).to_string();
        match self {
            Self::Day | Self::Family => (said("%-d %B"), said("%A")),
            Self::Month => (said("%B"), said("%Y")),
            Self::Week => {
                let (from, to) = self.range(day, first);
                span(from, to.saturating_sub(1.day()))
            }
            Self::Agenda => ("Upcoming".into(), String::new()),
        }
    }
}

/// What the hub says is on, and which of it somebody wants to see.
#[derive(Debug, Clone, Copy)]
pub struct OnPage<'a> {
    pub calendars: &'a [Calendar],
    pub occurrences: &'a [Occurrence],
    /// The calendars that are switched on.
    pub ticked: &'a HashSet<Uuid>,
    /// The only one to look at, whatever is switched on. Usually one that combines others.
    pub only: Option<Uuid>,
}

/// Whether an occurrence is still there once `gone` and the others in `scope` are deleted.
pub fn stays(one: &Occurrence, gone: &Occurrence, scope: Scope) -> bool {
    let is_same = one.event.is_some() && one.event == gone.event;
    !is_same
        || match scope {
            Scope::This => one.original != gone.original,
            Scope::ThisAndLater => one.original < gone.original,
            Scope::All => false,
        }
}

/// The photos of one day, from all calendars with photos that are shown.
#[derive(Debug, Clone, PartialEq)]
pub struct DayPhotos {
    /// The best ones first.
    pub best: Vec<WallPhoto>,
    pub count: u32,
}

impl<'a> OnPage<'a> {
    fn calendar(&self, id: Uuid) -> Option<&'a Calendar> {
        self.calendars.iter().find(|calendar| calendar.id == id)
    }

    /// The calendars whose events are shown.
    pub fn shown(&self) -> HashSet<Uuid> {
        let Some(only) = self.only else {
            return self.ticked.clone();
        };
        let (mut found, mut open) = (HashSet::new(), vec![only]);
        while let Some(id) = open.pop() {
            if found.insert(id)
                && let Some(CalendarContent::Combined { calendars }) = self.calendar(id).map(|c| &c.details.content)
            {
                open.extend(calendars);
            }
        }
        found
    }

    /// Every event and everything to do that is on and not switched off.
    pub fn visible(&self) -> Vec<Occurrence> {
        let shown = self.shown();
        let is_visible = |one: &&Occurrence| one.look.is_happening() && shown.contains(&one.calendar);
        self.occurrences.iter().filter(is_visible).cloned().collect()
    }

    /// What belongs next to a date and not among the events, such as the weather. There is not
    /// always room for all of them, so flag days come first, and then what is there on every day.
    pub fn marks(&self, day: Date, zone: &TimeZone) -> Vec<Occurrence> {
        let shown = self.shown();
        let is_there = |one: &&Occurrence| {
            let (first, last) = days(one, zone);
            one.look == Look::Mark && first <= day && day <= last && shown.contains(&one.calendar)
        };
        let mut marks: Vec<_> = self.occurrences.iter().filter(is_there).cloned().collect();
        let place = |id| self.calendars.iter().position(|calendar| calendar.id == id);
        let goes_on =
            |id| self.calendar(id).is_some_and(|it| matches!(it.details.content, CalendarContent::Provided { .. }));
        marks.sort_by_key(|mark| (goes_on(mark.calendar), place(mark.calendar)));
        marks
    }

    /// Where a new event goes: the first shown calendar that takes events.
    pub fn default_calendar(&self) -> Option<Uuid> {
        let shown = self.shown();
        let mut all = self.calendars.iter().filter(|calendar| calendar.details.content.can_change());
        all.clone().find(|calendar| shown.contains(&calendar.id)).or_else(|| all.next()).map(|calendar| calendar.id)
    }

    /// The shown ones that have photos of this day.
    pub fn with_photos(&self, day: Date, zone: &TimeZone) -> Vec<Uuid> {
        self.photos_on(day, zone).into_iter().map(|(calendar, ..)| calendar).collect()
    }

    pub fn photos(&self, day: Date, zone: &TimeZone) -> Option<DayPhotos> {
        let found = self.photos_on(day, zone);
        // An album and all photos can have the same ones. Whoever has more has most likely all of them.
        let count = found.iter().map(|(_, _, count)| *count).max()?;
        let mut best: Vec<WallPhoto> = Vec::new();
        for photo in found.into_iter().flat_map(|(_, photos, _)| photos) {
            if best.iter().all(|known| known.id != photo.id) {
                best.push(photo.clone());
            }
        }
        (!best.is_empty()).then_some(DayPhotos { count: count.max(best.len() as u32), best })
    }

    fn photos_on(&self, day: Date, zone: &TimeZone) -> Vec<(Uuid, &'a [WallPhoto], u32)> {
        let of_day = self.occurrences.iter().filter_map(|one| match &one.look {
            Look::Photos { photos, count } if days(one, zone).0 == day => {
                Some((one.calendar, photos.as_slice(), *count))
            }
            _ => None,
        });
        let mut found: Vec<_> = of_day.collect();
        // Most days have none, and nobody has to know then what is shown.
        if !found.is_empty() {
            let shown = self.shown();
            found.retain(|(calendar, ..)| shown.contains(calendar));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::Audience;
    use jiff::civil::date;

    use super::*;
    use crate::calendar::ahead::tests::event;

    #[test]
    fn pages_turn_by_what_they_show() {
        let (day, monday) = (date(2026, 12, 26), Weekday::Monday);
        assert_eq!(View::Week.range(day, monday), (date(2026, 12, 21), date(2026, 12, 28)));
        assert_eq!(View::Month.range(day, monday), (date(2026, 11, 30), date(2027, 1, 4)));
        assert_eq!(View::Month.turned(date(2026, 1, 31), 1), date(2026, 2, 1));
        assert_eq!(View::Week.turned(day, -1), date(2026, 12, 19));
        assert!(View::ALL.iter().enumerate().all(|(index, view)| *view as usize == index));
        assert_eq!(View::Month.heading(day, monday), ("December".into(), "2026".into()));
        assert_eq!(View::Day.heading(day, monday), ("26 December".into(), "Saturday".into()));
    }

    #[test]
    fn a_deleted_event_takes_the_right_ones_with_it() {
        let one = |id: u128, day: i8| Occurrence {
            event: Some(Uuid::from_u128(id)),
            original: Some(date(2026, 12, day).at(9, 0, 0, 0)),
            ..event("2026-12-21T09:00:00Z", "2026-12-21T10:00:00Z")
        };
        let all = [one(1, 7), one(1, 14), one(1, 21), one(2, 14)];
        let left = |scope| all.iter().map(|other| stays(other, &all[1], scope)).collect::<Vec<_>>();
        assert_eq!(left(Scope::This), [true, false, true, true]);
        assert_eq!(left(Scope::ThisAndLater), [true, false, false, true]);
        assert_eq!(left(Scope::All), [false, false, false, true]);
        let holiday = Occurrence { event: None, original: None, ..all[0].clone() };
        assert!(stays(&holiday, &holiday, Scope::All), "nobody can delete it");
    }

    #[test]
    fn a_calendar_that_combines_others_shows_what_is_in_them() {
        let calendar = |number: u128, content| Calendar {
            id: Uuid::from_u128(number),
            audience: Audience::Home,
            version: 1,
            details: CalendarDetails {
                name: "Family".into(),
                description: String::new(),
                color: String::new(),
                icon: None,
                people: Vec::new(),
                content,
            },
            to_add: None,
        };
        let id = Uuid::from_u128;
        let both = CalendarContent::Combined { calendars: vec![id(1), id(2)] };
        let calendars = [
            calendar(3, both),
            calendar(1, CalendarContent::Events),
            calendar(2, CalendarContent::Events),
            calendar(4, CalendarContent::Events),
        ];
        let on = |number| Occurrence { calendar: id(number), ..event("2026-12-26T09:00:00Z", "2026-12-26T10:00:00Z") };
        let mark = Occurrence { look: Look::Mark, ..on(2) };
        let occurrences = [on(1), on(2), on(4), mark.clone()];
        let ticked = HashSet::from([id(4)]);
        let page = OnPage { calendars: &calendars, occurrences: &occurrences, ticked: &ticked, only: None };
        let seen = |page: &OnPage| page.visible().iter().map(|one| one.calendar.as_u128()).collect::<Vec<_>>();
        assert_eq!((seen(&page), page.default_calendar()), (vec![4], Some(id(4))));
        let only = OnPage { only: Some(id(3)), ..page };
        assert_eq!((seen(&only), only.default_calendar()), (vec![1, 2], Some(id(1))));
        let zone = TimeZone::get("Europe/Paris").unwrap();
        assert_eq!(only.marks(date(2026, 12, 26), &zone), [mark]);
        assert!(page.marks(date(2026, 12, 26), &zone).is_empty());
        assert_eq!(only.photos(date(2026, 12, 26), &zone), None);
    }
}
