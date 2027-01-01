//! What is on next: over the calendar, on the page of a person, on Home and in the widget.

use hub_protocol::{
    Audience, Person,
    calendar::*,
    notices::{Thing, ThingKind},
    to_dos::Source,
};
use hub_words::{Region, planned_day};
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use super::is_bar;

/// What is further away than this only counts if there is nothing else.
const SOON: i32 = 7;

/// What is on now or comes next. Things that take whole days only count if there is nothing else.
pub fn next(occurrences: &[Occurrence], now: Timestamp) -> Option<&Occurrence> {
    occurrences.iter().filter(|it| is_ahead(it, now)).min_by_key(|it| (is_bar(it), it.starts_at))
}

/// Whether it still takes place, or does so now.
pub fn is_ahead(it: &Occurrence, now: Timestamp) -> bool {
    it.look.is_happening() && it.status != EventStatus::Cancelled && it.ends_at > now
}

/// When that is, seen from now, such as `in 20 minutes` or `tomorrow at 14:15`.
pub fn when(occurrence: &Occurrence, now: Timestamp, zone: &TimeZone, region: &Region) -> String {
    let starts = zone.to_datetime(occurrence.starts_at);
    let days = (starts.date() - zone.to_datetime(now).date()).get_days();
    let day = match days {
        ..=0 => "today".into(),
        1 => "tomorrow".into(),
        2..7 => starts.strftime("%A").to_string(),
        _ => starts.strftime("%A %-d %B").to_string(),
    };
    if is_bar(occurrence) {
        return day;
    }
    let time = region.time(starts.time());
    match (occurrence.starts_at.as_second() - now.as_second() + 59) / 60 {
        ..=0 => format!("until {}", region.time(zone.to_datetime(occurrence.ends_at).time())),
        1 => "in 1 minute".into(),
        minutes @ 2..60 => format!("in {minutes} minutes"),
        _ if days == 0 => format!("at {time}"),
        _ => format!("{day} at {time}"),
    }
}

/// The same day in a word or two, for where there is little room, such as `16:30` or `Tomorrow 14:00`.
pub fn soon(occurrence: &Occurrence, now: &ZonedDateTime, region: &Region) -> String {
    let starts = now.time_zone().to_datetime(occurrence.starts_at);
    let days = (starts.date() - now.date()).get_days();
    let is_long = is_bar(occurrence);
    let day = match days {
        ..=0 if is_long => return "Today".into(),
        ..=0 if occurrence.starts_at <= now.timestamp() => return "Now".into(),
        ..=0 => return region.time(starts.time()),
        1 => "Tomorrow".into(),
        2..7 => starts.strftime("%A").to_string(),
        _ => return starts.strftime("%-d %B").to_string(),
    };
    if is_long { day } else { format!("{day} {}", region.time(starts.time())) }
}

/// What a row of a widget says about an event besides its name.
#[derive(Debug, PartialEq, Eq)]
pub struct Beside {
    /// Below the name.
    pub below: String,
    /// At the end of the row, if there is room for it.
    pub end: Option<String>,
}

impl Beside {
    /// `day` is the one that it is on, if nothing above the row says so. Without room `has_end` is false, and then the
    /// time is below the name too.
    pub fn of(found: &Found, day: Option<Date>, has_end: bool, now: &ZonedDateTime, region: &Region) -> Self {
        let Found { occurrence, title, .. } = found;
        let clock = |at: Timestamp| region.time(now.time_zone().to_datetime(at).time());
        let is_long = is_bar(occurrence);
        let is_on = !is_long && occurrence.starts_at <= now.timestamp();
        let time = match () {
            () if is_long => "All day".to_owned(),
            () if is_on => "Now".to_owned(),
            () => clock(occurrence.starts_at),
        };
        // Where a private one is would tell what it is.
        let place = occurrence.location.lines().next().filter(|place| !place.is_empty() && !is_on);
        let place = place.filter(|_| *title == occurrence.title).map(str::to_owned);
        if !has_end {
            let when = if day.is_some() { soon(occurrence, now, region) } else { time };
            let place = place.filter(|_| day.is_none());
            let below = [Some(when), place].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
            return Self { below, end: None };
        }
        let until = (!is_long && done(occurrence).is_none()).then(|| format!("Until {}", clock(occurrence.ends_at)));
        let below = day.map(|day| near(day, now.date())).or(place).or(until).unwrap_or_default();
        Self { below, end: Some(time) }
    }
}

pub struct Known {
    pub occurrences: Vec<Occurrence>,
    pub calendars: Vec<Calendar>,
    pub people: Vec<Person>,
}

pub struct Found {
    pub occurrence: Occurrence,
    /// What to call it, see [`Self::covered`].
    pub title: String,
    pub color: String,
    pub icon: Option<String>,
    pub people: Vec<Person>,
    pub audience: Audience,
}

impl Found {
    /// The same where anybody in the room can read along: when a private one is, but not what.
    pub fn covered(self) -> Self {
        if self.audience == Audience::Home {
            return self;
        }
        Self { title: covered_title(&self.occurrence).into(), icon: None, people: vec![], ..self }
    }
}

/// What a private one is called where anybody can read it.
pub fn covered_title(occurrence: &Occurrence) -> &'static str {
    if matches!(occurrence.look, Look::Task { .. }) { "Private task" } else { "Private event" }
}

pub fn details(known: &Known, occurrence: Occurrence) -> Found {
    let calendar = known.calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
    let color = occurrence.color.clone().or_else(|| Some(calendar?.details.color.clone()));
    let icon = occurrence.icon.clone().or_else(|| calendar?.details.icon.clone());
    let person = |who: &Participant| known.people.iter().find(|person| person.id == who.person).cloned();
    let people = occurrence.people.iter().filter_map(person).collect();
    let audience = occurrence.seen_by(calendar);
    Found { title: occurrence.title.clone(), color: color.unwrap_or_default(), icon, people, audience, occurrence }
}

/// The name of a day. In the next week that is the one of the weekday alone.
pub fn near(day: Date, today: Date) -> String {
    match (day - today).get_days() {
        2..=6 => day.strftime("%A").to_string(),
        _ => planned_day(day, today),
    }
}

/// The day it is on. What began days ago and goes on is a part of today.
pub fn date(occurrence: &Occurrence, now: &ZonedDateTime) -> Date {
    now.time_zone().to_datetime(occurrence.starts_at).date().max(now.date())
}

/// What is on now or comes, the first thing first. Things that take whole days are the last of their day.
pub fn ahead<'a>(known: &'a Known, now: &ZonedDateTime) -> Vec<&'a Occurrence> {
    let counts = |it: &&Occurrence| is_ahead(it, now.timestamp()) && done(it) != Some(true);
    let mut ahead: Vec<&Occurrence> = known.occurrences.iter().filter(counts).collect();
    ahead.sort_by_key(|it| (date(it, now), is_bar(it), it.starts_at));
    ahead
}

/// The next ones of these. Those that take whole days only count if there is nothing else.
pub fn coming(known: &Known, ahead: &[&Occurrence], now: &ZonedDateTime, most: usize) -> Vec<Found> {
    let soon = now.date().saturating_add(SOON.days());
    let near: Vec<_> = ahead.iter().filter(|it| date(it, now) < soon).collect();
    let is_timed = |it: &&&&Occurrence| !is_bar(it);
    let timed: Vec<_> = near.iter().copied().filter(|it| is_timed(&it)).collect();
    let wanted = match (timed.is_empty(), near.is_empty()) {
        (false, _) => timed,
        (true, false) => near,
        (true, true) => ahead.iter().take(1).collect(),
    };
    wanted.into_iter().take(most).map(|it| details(known, (*it).clone()).covered()).collect()
}

pub struct Day {
    pub date: Date,
    pub found: Vec<Found>,
}

/// The next days that have something on.
pub fn by_day(known: &Known, ahead: &[&Occurrence], now: &ZonedDateTime) -> Vec<Day> {
    let mut days: Vec<Day> = Vec::new();
    for it in ahead {
        let (date, found) = (date(it, now), details(known, (*it).clone()).covered());
        match days.last_mut().filter(|day| day.date == date) {
            Some(day) => day.found.push(found),
            None => days.push(Day { date, found: vec![found] }),
        }
    }
    days
}

/// What there is to do on this screen in the next days, and what was done today. That stays until tomorrow, so that
/// nothing jumps under the pointer. What repeats counts once.
pub fn tasks_of<'a>(known: &'a Known, screen: Uuid, now: &ZonedDateTime) -> Vec<&'a Occurrence> {
    let is_its = |it: &Occurrence| {
        known.calendars.iter().any(|calendar| calendar.id == it.calendar && screen_of(calendar) == Some(screen))
    };
    let soon = now.date().saturating_add(SOON.days());
    let mut seen = Vec::new();
    let mut all: Vec<&Occurrence> = known.occurrences.iter().filter(|it| done(it).is_some() && is_its(it)).collect();
    all.sort_by_key(|it| it.starts_at);
    all.retain(|it| {
        let (day, is_done) = (date(it, now), done(it) == Some(true));
        let is_new = !seen.contains(&(it.event, &it.title));
        let counts = is_new && day < soon && (!is_done || day == now.date());
        counts.then(|| seen.push((it.event, &it.title))).is_some()
    });
    all
}

/// Which of these tasks there is room for. What is done makes room for the rest, but only a moment after somebody ticked
/// it off, so that they see it happen.
pub fn in_view(all: &[&Occurrence], most: usize, is_ticked: impl Fn(&Occurrence) -> bool) -> Vec<bool> {
    let mut shown = vec![false; all.len()];
    let counts = |it: &Occurrence| done(it) == Some(false) || is_ticked(it);
    let first = (0..all.len()).filter(|index| counts(all[*index]));
    let then = (0..all.len()).filter(|index| !counts(all[*index]));
    first.chain(then).take(most).for_each(|index| shown[index] = true);
    shown
}

/// Whether it is something to do, and done.
pub fn done(occurrence: &Occurrence) -> Option<bool> {
    match occurrence.look {
        Look::Task { done } => Some(done),
        _ => None,
    }
}

/// The event, or one of its days, for a task that is about it. `None` for what isn't an event of this home, such as the
/// moon, or what is something to do already.
pub fn source_of(occurrence: &Occurrence, calendars: &[Calendar]) -> Option<Source> {
    if done(occurrence).is_some() {
        return None;
    }
    let event = occurrence.event?;
    let calendar = calendars.iter().find(|calendar| calendar.id == occurrence.calendar)?;
    let day = occurrence.original.map(|original| format!("@{}", original.date())).unwrap_or_default();
    Some(Source {
        thing: Thing::new(ThingKind::Event, format!("{event}{day}")),
        title: occurrence.title.clone(),
        audience: occurrence.audience.unwrap_or(calendar.audience),
    })
}

/// Whether what is under the titles in this calendar is where something is. For a day that the hub works out, it is
/// anything worth a second line, such as the wind or what a holiday is called there.
pub fn says_where(calendar: &Calendar) -> bool {
    calendar.details.content.has_events()
}

/// The screen that fills this calendar, if one does.
pub fn screen_of(calendar: &Calendar) -> Option<Uuid> {
    match &calendar.details.content {
        CalendarContent::Provided { by, .. } => by.strip_prefix("screen:")?.parse().ok(),
        _ => None,
    }
}

/// Whether one of them is filled by something that the AI made.
pub fn shows_what_ai_made(calendars: &[Calendar]) -> bool {
    calendars.iter().any(is_made_by_ai)
}

/// That can show anything the hub knows, so nobody can say which changes matter to it. To-do is a program as well.
pub fn is_made_by_ai(calendar: &Calendar) -> bool {
    match &calendar.details.content {
        CalendarContent::Live { view } => view != "calendar_birthdays",
        _ => screen_of(calendar).is_some(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn event(start: &str, end: &str) -> Occurrence {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let (starts_at, ends_at): (Timestamp, Timestamp) = (start.parse().unwrap(), end.parse().unwrap());
        Occurrence {
            calendar: Default::default(),
            event: None,
            audience: Some(Audience::Home),
            original: None,
            title: "Dentist".into(),
            when: When::Times {
                start: zone.to_datetime(starts_at),
                end: zone.to_datetime(ends_at),
                time_zone: "Europe/Paris".into(),
                end_time_zone: None,
            },
            starts_at,
            ends_at,
            moment: None,
            location: String::new(),
            notes: String::new(),
            sky: None,
            color: None,
            icon: None,
            look: Look::Event,
            check: None,
            to_move: None,
            busy: true,
            status: EventStatus::Confirmed,
            people: vec![],
            guests: vec![],
            reminders: vec![],
            meeting: None,
        }
    }

    fn known() -> Known {
        let named = |title: &str, start: &str, end: &str| Occurrence { title: title.into(), ..event(start, end) };
        let occurrences = vec![
            named("Breakfast", "2026-12-22T07:00:00Z", "2026-12-22T08:00:00Z"),
            named("Football", "2026-12-24T15:00:00Z", "2026-12-24T16:00:00Z"),
            named("Dentist", "2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z"),
            Occurrence {
                look: Look::Task { done: false },
                ..named("Chore", "2026-12-23T09:20:00Z", "2026-12-23T10:00:00Z")
            },
            named("Trip", "2027-01-22T09:20:00Z", "2027-01-22T10:00:00Z"),
        ];
        Known { occurrences, calendars: vec![], people: vec![] }
    }

    fn now() -> ZonedDateTime {
        "2026-12-22T09:00:00Z".parse::<Timestamp>().unwrap().to_zoned_datetime(TimeZone::UTC)
    }

    #[test]
    fn says_when_the_way_people_do() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let region = Region::from_locale("nb-NO");
        let at = |time: &str| time.parse::<Timestamp>().unwrap();
        let now = at("2026-12-22T09:00:00Z");
        let dentist = event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z");
        assert_eq!(when(&dentist, now, &zone, &region), "in 20 minutes");
        assert!(when(&dentist, at("2026-12-22T09:30:00Z"), &zone, &region).starts_with("until "));
        // Eleven in the evening in London is already the next day in Paris.
        let late = event("2026-12-22T23:30:00Z", "2026-12-23T00:30:00Z");
        assert!(when(&late, now, &zone, &region).starts_with("tomorrow at "));
        assert_eq!(next(&[late, dentist], now).unwrap().starts_at, at("2026-12-22T09:20:00Z"));
    }

    #[test]
    fn what_is_far_away_waits() {
        let known = known();
        let titles = |most| {
            let found = coming(&known, &ahead(&known, &now()), &now(), most);
            found.into_iter().map(|found| found.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(1), ["Dentist"]);
        assert_eq!(titles(9), ["Dentist", "Chore", "Football"]);
    }

    #[test]
    fn what_nobody_knows_enough_about_is_covered() {
        let known = known();
        let shown = |audience| details(&known, Occurrence { audience, ..known.occurrences[0].clone() }).covered().title;
        assert_eq!(shown(Some(Audience::Home)), "Breakfast");
        assert_eq!(shown(Some(Audience::Private)), "Private event");
        assert_eq!(shown(None), "Private event", "its calendar isn't there, which would say who can see it");
    }

    #[test]
    fn a_row_says_the_day_with_and_without_room_at_its_end() {
        let region = Region::from_locale("nb-NO");
        let known = known();
        let row = |start: &str, end: &str, place: &str, has_end| {
            let it = Occurrence { location: place.into(), ..event(start, end) };
            let day = Some(date(&it, &now())).filter(|day| *day != now().date());
            let Beside { below, end } = Beside::of(&details(&known, it), day, has_end, &now(), &region);
            (below, end.unwrap_or_default())
        };
        let said = |below: &str, end: &str| (below.to_owned(), end.to_owned());
        let today = |has_end| row("2026-12-22T14:00:00Z", "2026-12-22T15:00:00Z", "Main Street 2\nOslo", has_end);
        assert_eq!(today(true), said("Main Street 2", "14:00"));
        assert_eq!(today(false), said("14:00  ·  Main Street 2", ""));
        let tomorrow = |has_end| row("2026-12-23T14:00:00Z", "2026-12-23T15:00:00Z", "Main Street 2", has_end);
        assert_eq!(tomorrow(true), said("Tomorrow", "14:00"));
        assert_eq!(tomorrow(false), said("Tomorrow 14:00", ""));
        let friday = |has_end| row("2026-12-25T08:00:00Z", "2026-12-25T09:00:00Z", "", has_end);
        assert_eq!(friday(true), said("Friday", "08:00"));
        assert_eq!(friday(false), said("Friday 08:00", ""));
        let is_on = |has_end| row("2026-12-22T08:00:00Z", "2026-12-22T10:00:00Z", "Main Street 2", has_end);
        assert_eq!(is_on(true), said("Until 10:00", "Now"));
        assert_eq!(is_on(false), said("Now", ""));
    }

    #[test]
    fn what_is_done_makes_room() {
        let task = |title: &str, done| Occurrence {
            title: title.into(),
            look: Look::Task { done },
            ..event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z")
        };
        let all = [task("Bake", true), task("Wrap", false), task("Water", false), task("Clean", true)];
        let all: Vec<&Occurrence> = all.iter().collect();
        assert_eq!(in_view(&all, 2, |_| false), [false, true, true, false]);
        assert_eq!(in_view(&all, 2, |it| it.title == "Bake"), [true, true, false, false], "somebody still looks at it");
        assert_eq!(in_view(&all, 3, |_| false), [true, true, true, false]);
        assert_eq!(in_view(&all, 9, |_| false), [true; 4]);
    }

    #[test]
    fn days_without_anything_are_left_out() {
        let known = known();
        let days = by_day(&known, &ahead(&known, &now()), &now());
        let seen: Vec<(String, usize)> = days.iter().map(|day| (day.date.to_string(), day.found.len())).collect();
        let expected = [("2026-12-22", 1), ("2026-12-23", 1), ("2026-12-24", 1), ("2027-01-22", 1)];
        assert_eq!(seen, expected.map(|(date, count)| (date.to_owned(), count)));
    }
}
