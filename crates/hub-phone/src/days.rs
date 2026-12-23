//! The calendar, day by day.

use std::{collections::HashMap, sync::Arc};

use hub_client::{
    Session,
    protocol::calendar::{
        Agenda, AgendaRequest, Audience, Calendar, CalendarContent, DeleteEvent, EventDetails, EventDraft, EventStatus,
        Look, Occurrence, ReadText, Reply, When,
    },
    time_zone,
};
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Home, Result, Trouble, Watch, home::id, kept, running::run};

const TOPICS: &[&str] = &["calendars", "events", "entities", "links", "people", "places", "followed_calendars"];

/// The longest reminder people can choose is a week. The rest is for a phone that does not see the hub for a while.
const REMIND_DAYS: i32 = 30;

/// One day, with everything that is on.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Day {
    /// Such as `2026-12-24`.
    pub date: String,
    /// Small things to know about the day, such as the weather or a full moon.
    pub marks: Vec<Entry>,
    /// Whole days first, then in the order they start.
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Entry {
    /// Different for everything on one day.
    pub id: String,
    /// The event, for [`Home::delete_event`]. None for holidays and other days that nobody can change.
    pub event: Option<String>,
    /// Which one of a repeating event.
    pub original: Option<String>,
    pub title: String,
    /// One emoji.
    pub icon: Option<String>,
    /// Such as `#3F7AE0`. Show it so that it fits light and dark.
    pub color: String,
    pub calendar: String,
    /// Whether only this person can see it.
    pub is_private: bool,
    pub all_day: bool,
    /// Milliseconds since 1970.
    pub starts_at: i64,
    pub ends_at: i64,
    /// Whether it began on an earlier day, or goes on the day after.
    pub from_before: bool,
    pub goes_on: bool,
    pub location: String,
    /// The first names of who it is for.
    pub people: Vec<String>,
    /// Photos of the day, the best one first.
    pub photos: Vec<String>,
}

/// What the hub said last, as the phone keeps it.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Known {
    from: Date,
    to: Date,
    agenda: Agenda,
    calendars: Vec<Calendar>,
    people: HashMap<Uuid, String>,
}

impl Known {
    async fn ask(session: &Session, from: Date, to: Date) -> Result<Self> {
        let request = AgendaRequest { from, to, time_zone: time_zone(), calendars: vec![] };
        let (agenda, calendars, people) =
            tokio::try_join!(session.agenda(&request), session.calendars(), session.people())?;
        let people = people.into_iter().map(|person| (person.person.id, person.person.name)).collect();
        Ok(Self { from, to, agenda, calendars, people })
    }

    fn days(&self, from: Date, to: Date, zone: &TimeZone) -> Vec<Day> {
        let calendars: HashMap<_, _> = self.calendars.iter().map(|calendar| (calendar.id, calendar)).collect();
        let mut days: Vec<_> = from
            .series(1.day())
            .take_while(|day| *day < to)
            .map(|day| Day { date: day.to_string(), marks: vec![], entries: vec![] })
            .collect();
        for occurrence in &self.agenda.occurrences {
            if occurrence.status == EventStatus::Cancelled {
                continue;
            }
            let (first, last) = span(occurrence, zone);
            let mut day = first.max(from);
            while day <= last && day < to {
                let Ok(index) = usize::try_from(day.duration_since(from).as_hours() / 24) else { break };
                let entry = self.entry(occurrence, calendars.get(&occurrence.calendar).copied(), day, first, last);
                let Some(on) = days.get_mut(index) else { break };
                if occurrence.look == Look::Mark {
                    on.marks.push(entry)
                } else {
                    on.entries.push(entry)
                }
                day = day.saturating_add(1.day());
            }
        }
        for day in &mut days {
            day.entries.sort_by_key(|entry| (!(entry.all_day || entry.from_before), entry.starts_at));
        }
        days
    }

    fn entry(&self, occurrence: &Occurrence, calendar: Option<&Calendar>, day: Date, first: Date, last: Date) -> Entry {
        let details = calendar.map(|calendar| &calendar.details);
        let color = occurrence.color.as_ref().or(details.map(|details| &details.color));
        let first_name = |person: &Uuid| {
            let name = self.people.get(person)?;
            Some(hub_client::messenger::words::first_name(name).to_owned())
        };
        let going = occurrence.people.iter().filter(|who| who.reply != Reply::No);
        Entry {
            id: format!(
                "{} {} {} {day}",
                occurrence.calendar,
                occurrence.event.map_or_else(|| occurrence.title.clone(), |event| event.to_string()),
                occurrence.starts_at,
            ),
            event: occurrence.event.map(|event| event.to_string()),
            original: occurrence.original.map(|original| original.to_string()),
            title: occurrence.title.clone(),
            icon: occurrence.icon.clone().or_else(|| details?.icon.clone()),
            color: color.cloned().unwrap_or_else(|| "#3F7AE0".into()),
            calendar: details.map(|details| details.name.clone()).unwrap_or_default(),
            is_private: calendar.is_some_and(|calendar| calendar.audience == Audience::OnlyMe),
            all_day: matches!(occurrence.when, When::Days { .. }),
            starts_at: occurrence.starts_at.as_millisecond(),
            ends_at: occurrence.ends_at.as_millisecond(),
            from_before: day > first,
            goes_on: day < last,
            location: occurrence.location.clone(),
            people: going.filter_map(|who| first_name(&who.person)).collect(),
            photos: match &occurrence.look {
                Look::Photos { photos, .. } => photos.iter().map(Uuid::to_string).collect(),
                _ => vec![],
            },
        }
    }
}

/// The first and the last day of something, where the phone is.
fn span(occurrence: &Occurrence, zone: &TimeZone) -> (Date, Date) {
    match &occurrence.when {
        When::Days { first, last } => (*first, *last),
        When::Times { .. } => {
            let day = |moment: Timestamp| moment.to_zoned_datetime(zone.clone()).date();
            let first = day(occurrence.starts_at);
            // What ends at midnight is not on the next day.
            let last =
                day(occurrence.ends_at.saturating_sub(SignedDuration::from_nanos(1)).unwrap_or(occurrence.ends_at));
            (first, last.max(first))
        }
    }
}

#[uniffi::export(with_foreign)]
pub trait DaysWatcher: Send + Sync {
    /// Every day that was asked for, also those with nothing on.
    fn days(&self, days: Vec<Day>);
}

/// Something for the phone to say at a certain time, by itself: also without the hub, and when the app is closed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Reminder {
    /// The same for the same reminder, every time.
    pub id: String,
    pub at: i64,
    pub title: String,
    pub starts_at: i64,
    pub all_day: bool,
    pub location: String,
}

#[uniffi::export(with_foreign)]
pub trait RemindersWatcher: Send + Sync {
    /// All that are still to come, the next one first. They take the place of those before.
    fn reminders(&self, reminders: Vec<Reminder>);
}

#[uniffi::export]
impl Home {
    /// So many days from one like `2026-12-24`.
    pub fn watch_days(&self, from: String, count: u32, watcher: Arc<dyn DaysWatcher>) -> Result<Arc<Watch>> {
        let from: Date = from.parse().map_err(|_| Trouble::Broken)?;
        let to = from.saturating_add(i64::from(count.min(400)).days());
        let (session, mut changes, file) = (self.session.clone(), self.changes(), self.folder.join("calendar.json"));
        Ok(Watch::over(async move {
            let zone = TimeZone::system();
            // What was there last is better than nothing, as far as it goes.
            if let Some(last) = kept::read::<Known>(&file).filter(|last| last.from <= from && last.to > from) {
                watcher.days(last.days(from, to.min(last.to), &zone));
            }
            loop {
                if let Ok(known) = Known::ask(&session, from, to).await {
                    // Far away days are not worth forgetting the near ones for.
                    if (from..to).contains(&ZonedDateTime::now().date()) {
                        kept::write(&file, &known);
                    }
                    watcher.days(known.days(from, to, &zone));
                }
                if !changes.about(TOPICS).await {
                    return;
                }
            }
        }))
    }

    pub fn watch_reminders(&self, watcher: Arc<dyn RemindersWatcher>) -> Arc<Watch> {
        let (session, mut changes, me) = (self.session.clone(), self.changes(), self.me.person.id);
        Watch::over(async move {
            loop {
                let today = ZonedDateTime::now().date();
                let to = today.saturating_add(REMIND_DAYS.days());
                let request = AgendaRequest { from: today, to, time_zone: time_zone(), calendars: vec![] };
                if let Ok(agenda) = session.agenda(&request).await {
                    watcher.reminders(reminders(&agenda.occurrences, me, Timestamp::now()));
                }
                if !changes.about(TOPICS).await {
                    return;
                }
            }
        })
    }

    /// Understands something like `Lunch with Anna on Friday at 1`, without saving it.
    pub async fn read_event(&self, text: String, clock_24: bool) -> Result<Arc<Draft>> {
        let session = self.session.clone();
        run(async move {
            let now = ZonedDateTime::now().datetime();
            let typed = ReadText { text, now, time_zone: time_zone(), clock_24 };
            let (draft, calendars) = tokio::try_join!(session.read_event(&typed), session.calendars())?;
            Ok(Arc::new(Draft { calendar: choose(&draft, &calendars), draft }))
        })
        .await
    }

    /// Puts it on the calendar.
    pub async fn add_event(&self, draft: Arc<Draft>) -> Result<()> {
        let session = self.session.clone();
        run(async move {
            let calendar = draft.calendar.as_ref().ok_or_else(|| Trouble::Refused {
                reason: "There is no calendar to put this on. Make one in the app on a computer first.".into(),
            })?;
            let EventDraft { title, when, repeat, location, people, .. } = draft.draft.clone();
            let people = people
                .into_iter()
                .map(|person| hub_client::protocol::calendar::Participant { person, reply: Reply::default() });
            session
                .add_event(&EventDetails {
                    calendar: calendar.id,
                    title,
                    when,
                    repeat,
                    location,
                    notes: String::new(),
                    color: None,
                    icon: None,
                    busy: true,
                    status: EventStatus::Confirmed,
                    reminders: vec![],
                    people: people.collect(),
                    about: vec![],
                })
                .await?;
            Ok(())
        })
        .await
    }

    /// Removes an event, or only one time that it happens. Returns a name with which it can be taken back.
    pub async fn delete_event(&self, event: String, original: Option<String>) -> Result<String> {
        let session = self.session.clone();
        run(async move {
            let original = original.map(|time| time.parse().map_err(|_| Trouble::Broken)).transpose()?;
            let scope = match original {
                Some(_) => hub_client::protocol::calendar::Scope::This,
                None => hub_client::protocol::calendar::Scope::All,
            };
            let undo = Uuid::now_v7();
            session.delete_event(id(&event)?, &DeleteEvent { scope, original, undo: Some(undo) }).await?;
            Ok(undo.to_string())
        })
        .await
    }

    pub async fn take_back_change(&self, undo: String) -> Result<()> {
        let session = self.session.clone();
        run(async move { Ok(session.undo_event_change(id(&undo)?).await?) }).await
    }
}

/// Where it goes if nobody says anything else: where events like it went before, or the first calendar of the family.
fn choose(draft: &EventDraft, calendars: &[Calendar]) -> Option<Calendar> {
    let mut open: Vec<_> =
        calendars.iter().filter(|calendar| calendar.details.content == CalendarContent::Events).collect();
    open.sort_by_key(|calendar| (Some(calendar.id) != draft.calendar, calendar.audience == Audience::OnlyMe));
    open.first().map(|calendar| (*calendar).clone())
}

/// An event as it was understood, before it is saved.
#[derive(uniffi::Object)]
pub struct Draft {
    draft: EventDraft,
    calendar: Option<Calendar>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DraftLook {
    pub title: String,
    pub all_day: bool,
    /// Milliseconds since 1970. The end of whole days is the last moment of the last one.
    pub starts_at: i64,
    pub ends_at: i64,
    /// How it repeats, in words.
    pub repeats: Option<String>,
    pub location: String,
    pub calendar: Option<String>,
    pub color: Option<String>,
    pub is_private: bool,
}

#[uniffi::export]
impl Draft {
    pub fn look(&self) -> DraftLook {
        let moment = |time: jiff::civil::DateTime, zone: TimeZone| {
            time.to_zoned_datetime(zone).map_or(0, |moment| moment.timestamp().as_millisecond())
        };
        let (all_day, starts_at, ends_at) = match &self.draft.when {
            When::Days { first, last } => {
                let here = TimeZone::system();
                let start = moment(first.at(0, 0, 0, 0), here.clone());
                (true, start, moment(last.at(23, 59, 59, 0), here))
            }
            When::Times { start, end, time_zone, end_time_zone } => {
                let zone = |name: &str| TimeZone::get(name).unwrap_or_else(|_| TimeZone::system());
                let ends_in = zone(end_time_zone.as_ref().unwrap_or(time_zone));
                (false, moment(*start, zone(time_zone)), moment(*end, ends_in))
            }
        };
        let details = self.calendar.as_ref().map(|calendar| &calendar.details);
        DraftLook {
            title: self.draft.title.clone(),
            all_day,
            starts_at,
            ends_at,
            repeats: self.draft.repeats.clone(),
            location: self.draft.location.clone(),
            calendar: details.map(|details| details.name.clone()),
            color: details.map(|details| details.color.clone()),
            is_private: self.calendar.as_ref().is_some_and(|calendar| calendar.audience == Audience::OnlyMe),
        }
    }
}

fn reminders(occurrences: &[Occurrence], person: Uuid, now: Timestamp) -> Vec<Reminder> {
    let mut found = Vec::new();
    for occurrence in occurrences {
        let declined = occurrence.people.iter().any(|who| who.person == person && who.reply == Reply::No);
        if declined || occurrence.status == EventStatus::Cancelled {
            continue;
        }
        for minutes in &occurrence.reminders {
            let before = SignedDuration::from_mins(i64::from(*minutes));
            let Some(at) = occurrence.starts_at.checked_sub(before).ok().filter(|at| *at > now) else { continue };
            found.push(Reminder {
                id: format!(
                    "{} {} {minutes}",
                    occurrence.event.map_or_else(|| occurrence.title.clone(), |event| event.to_string()),
                    occurrence.starts_at,
                ),
                at: at.as_millisecond(),
                title: occurrence.title.clone(),
                starts_at: occurrence.starts_at.as_millisecond(),
                all_day: matches!(occurrence.when, When::Days { .. }),
                location: occurrence.location.clone(),
            });
        }
    }
    found.sort_by_key(|reminder| (reminder.at, reminder.starts_at));
    found
}
