//! Calendars the way other programs keep them: every event is a small file, together with everything that was done to
//! single occurrences of it.

use std::collections::{BTreeSet, HashMap, HashSet};

use hub_dates::{Happening, expand};
use hub_protocol::{
    Audience, Reader,
    calendar::{AgendaRequest, Calendar, CalendarContent, EditCalendar, EventDetails, Look, Occurrence},
    homes::Access,
};
use jiff::{Timestamp, ToSpan, tz::TimeZone};
use uuid::Uuid;

use crate::{
    CalendarError, Calendars, Result, Stores, Viewer, agenda, check_event,
    guests::come_along,
    homes, ics, invalid,
    store::{Change, Row, Store},
};

/// How much of a calendar that fills itself is written out, in days before and after today.
const BEFORE: i32 = 200;
const AFTER: i32 = 590;

/// The furthest a program can look at events that repeat.
const YEARS_AHEAD: i32 = 10;

/// What one program can see of the calendars of one person.
pub struct Shelf<'a> {
    calendars: &'a Calendars,
    stores: Stores,
    viewer: Viewer,
    /// Whether that includes what only this person can see.
    private: bool,
    /// The only calendar on it, and what can be done with that, if this is for another home. See [`homes`].
    lent: Option<Lent>,
    /// Programs do not say where they are. The hub is at home, so its time zone is a good guess.
    zone: TimeZone,
}

struct Lent {
    calendar: Uuid,
    access: Access,
    /// Who can see it here. What it shows from other calendars must be for the same people, or for everybody at home.
    audience: Audience,
}

/// An event and the occurrences of it that are different.
pub struct Item {
    /// The last part of its address.
    pub name: String,
    pub event: Row,
    pub changed: Vec<Row>,
    /// What another home may do with it, if this is what they see.
    pub seen_with: Option<Access>,
}

impl Item {
    fn new(event: Row) -> Self {
        let name = event.file.clone().unwrap_or_else(|| format!("{}.ics", event.id));
        Self { name, event, changed: vec![], seen_with: None }
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        std::iter::once(&self.event).chain(&self.changed)
    }

    /// Changes whenever anything in the file does.
    pub fn tag(&self) -> String {
        hub_dav::tag(
            self.rows()
                .flat_map(|row| [row.id.to_string(), row.version.to_string(), row.updated_at.to_string()])
                .chain(self.seen_with.map(|access| format!("{access:?}"))),
        )
    }

    /// What the file says about itself, such as its title.
    pub fn says(&self, property: &str) -> Option<String> {
        let text = match property.to_ascii_uppercase().as_str() {
            "UID" => ics::uid(&self.event),
            "SUMMARY" => self.event.title.clone(),
            "LOCATION" => self.event.location.clone(),
            "DESCRIPTION" => self.event.notes.clone(),
            _ => return None,
        };
        Some(text).filter(|text| !text.is_empty())
    }
}

impl Calendars {
    pub async fn shelf(&self, viewer: Viewer, private: bool) -> Result<Shelf<'_>> {
        let stores = self.stores(viewer).await?;
        Ok(Shelf { calendars: self, stores, viewer, private, lent: None, zone: TimeZone::system() })
    }
}

impl Shelf<'_> {
    /// Leaves nothing on it but what another home may see of one calendar.
    pub async fn lend(&mut self, calendar: Uuid, access: Access) -> Result<()> {
        let audience = self.stores.calendar(calendar).await.map_or(Audience::Home, |found| found.audience);
        self.private = audience == Audience::Private;
        self.lent = Some(Lent { calendar, access, audience });
        Ok(())
    }

    pub fn store(&self, calendar: &Calendar) -> Result<&Store> {
        self.stores.of(calendar.audience)
    }

    /// Whether calendars for these people can be seen here.
    fn shows(&self, audience: Audience) -> bool {
        audience == Audience::Home
            || match &self.lent {
                Some(lent) => audience == lent.audience,
                None => self.private,
            }
    }

    /// Combined calendars are left out, because programs would show everything in them twice.
    pub async fn calendars(&self) -> Result<Vec<Calendar>> {
        let mut all = self.stores.calendars().await?;
        if let Some(lent) = &self.lent {
            all.retain(|calendar| calendar.id == lent.calendar);
            return Ok(all);
        }
        all.retain(|calendar| {
            self.shows(calendar.audience) && !matches!(calendar.details.content, CalendarContent::Combined { .. })
        });
        Ok(all)
    }

    pub async fn calendar(&self, id: Uuid) -> Result<Calendar> {
        self.calendars().await?.into_iter().find(|calendar| calendar.id == id).ok_or(CalendarError::NotFound)
    }

    pub async fn items(&self, calendar: &Calendar) -> Result<Vec<Item>> {
        let Some(Lent { access, .. }) = self.lent else { return self.all_items(calendar).await };
        let all = self.stores.calendars().await?.into_iter().map(|calendar| (calendar.id, calendar)).collect();
        let mut items = vec![];
        for part in agenda::real_calendars(&all, vec![calendar.id]) {
            // What yet another home shares with this one is not ours to show.
            let is_theirs = matches!(part.details.content, CalendarContent::Shared { .. });
            if !is_theirs && self.shows(part.audience) {
                items.extend(self.all_items(part).await?.into_iter().flat_map(|item| homes::shown(item, access)));
            }
        }
        Ok(items)
    }

    /// The tables behind a calendar that have to stay in this home. Anything with a date can appear in a calendar.
    pub async fn shown_by(&self, calendar: Uuid) -> Result<Vec<String>> {
        let all = self.stores.calendars().await?.into_iter().map(|calendar| (calendar.id, calendar)).collect();
        let mut tables = BTreeSet::new();
        for part in agenda::real_calendars(&all, vec![calendar]) {
            if let CalendarContent::Live { view } = &part.details.content {
                tables.extend(self.stores.of(part.audience)?.tables_behind(view).await?);
            }
        }
        tables.retain(|table| hub_homes::stays_here(std::slice::from_ref(table)));
        Ok(tables.into_iter().collect())
    }

    async fn all_items(&self, calendar: &Calendar) -> Result<Vec<Item>> {
        if !calendar.details.content.has_events() {
            return self.found_days(calendar).await;
        }
        let rows = self.stores.of(calendar.audience)?.events_of(calendar.id).await?;
        let (events, changed): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.series_id.is_none());
        let mut items: Vec<_> = events.into_iter().map(Item::new).collect();
        let places: HashMap<Uuid, usize> =
            items.iter().enumerate().map(|(index, item)| (item.event.id, index)).collect();
        for row in changed {
            if let Some(index) = row.series_id.and_then(|series| places.get(&series)) {
                items[*index].changed.push(row);
            }
        }
        Ok(items)
    }

    /// Moon phases, holidays and birthdays, which are not stored anywhere.
    async fn found_days(&self, calendar: &Calendar) -> Result<Vec<Item>> {
        let today = self.zone.to_datetime(Timestamp::now()).date();
        let request = AgendaRequest {
            from: today.saturating_sub(BEFORE.days()),
            to: today.saturating_add(AFTER.days()),
            time_zone: self.zone.iana_name().unwrap_or("UTC").to_owned(),
            calendars: vec![calendar.id],
        };
        // Without access to what is private, only what the whole family may see.
        let viewer = self.private.then_some(self.viewer);
        let found = agenda::agenda(&self.stores, viewer, &request, &Reader::default()).await?.occurrences;
        // Programs can only show words.
        let found = found.into_iter().filter(|day| !matches!(day.look, Look::Photos { .. }));
        Ok(found.map(|day| Item::new(found_day(day))).collect())
    }

    pub async fn item(&self, calendar: &Calendar, name: &str) -> Result<Option<Item>> {
        Ok(self.items(calendar).await?.into_iter().find(|item| item.name == name))
    }

    pub fn file(&self, item: &Item) -> Result<String> {
        let rows: Vec<Row> = item.rows().cloned().collect();
        ics::write("", &rows, &self.zone)
    }

    /// The whole calendar as one file.
    pub async fn whole_file(&self, calendar: &Calendar) -> Result<String> {
        let items = self.items(calendar).await?;
        let rows: Vec<Row> = items.iter().flat_map(Item::rows).cloned().collect();
        ics::write(&calendar.details.name, &rows, &self.zone)
    }

    /// All events in one file, for programs that follow a calendar by its address.
    pub async fn everything(&self) -> Result<String> {
        let mut rows = vec![];
        for calendar in self.calendars().await? {
            rows.extend(self.items(&calendar).await?.iter().flat_map(Item::rows).cloned());
        }
        ics::write("Home", &rows, &self.zone)
    }

    /// Whether anything of an event happens between two moments.
    pub fn happens(&self, item: &Item, from: Option<Timestamp>, to: Option<Timestamp>) -> bool {
        let (from, to) = (from.unwrap_or(Timestamp::MIN), to.unwrap_or(Timestamp::MAX));
        let happens = |row: &Row| {
            let (mut from, mut to) = (from, to);
            if row.repeat.is_some() {
                let start = hub_dates::day_start(row.starts.date().saturating_sub(1.day()), &TimeZone::UTC);
                from = from.max(start);
                let latest = TimeZone::UTC.to_datetime(from).saturating_add(YEARS_AHEAD.years());
                to = to.min(TimeZone::UTC.to_timestamp(latest).unwrap_or(Timestamp::MAX));
            }
            let is_left = |found: &Happening| {
                let replaced = item.changed.iter().any(|other| other.original == Some(found.original));
                row.repeat.is_none() || !(replaced || row.skipped.contains(&found.original))
            };
            from < to
                && expand(&row.when(), row.repeat.as_ref(), from, to, &self.zone)
                    .is_ok_and(|found| found.iter().any(is_left))
        };
        item.rows().any(happens)
    }

    /// Saves a file as another program wrote it. `before` is what was there under that name.
    pub async fn put(&self, calendar: &Calendar, name: &str, text: &str, before: Option<Item>) -> Result<()> {
        let calendar = self.stores.writable(calendar.id).await?;
        let zone = self.zone.iana_name().unwrap_or("UTC");
        let before = match before {
            Some(shown) if self.lent.is_some() => Some(self.whole(&calendar, shown).await?),
            before => before,
        };
        let known = before.as_ref().and_then(|item| item.event.repeat.as_ref());
        let mut read = ics::read_again(text, calendar.id, self.viewer.person, zone, known)?;
        if self.lent.is_some() {
            // Whoever let them do that did not write it. And when to remind whom is nothing that they decide.
            for row in &mut read.rows {
                row.created_by = None;
                row.reminders.clear();
            }
        }
        if let Some(problem) = read.skipped.into_iter().next() {
            return invalid(problem);
        }
        let (changed, mut events): (Vec<_>, Vec<_>) = read.rows.into_iter().partition(|row| row.series_id.is_some());
        if events.is_empty() {
            return invalid("There is no event in this file");
        }
        let mut event = events.remove(0);
        if events.iter().any(|row| row.uid != event.uid) {
            return invalid("There is more than one event in this file");
        }
        event.file = Some(name.into());

        let mut changes = vec![];
        let mut stored = vec![];
        match before {
            Some(before) => {
                let gone = |old: &&Row| !changed.iter().any(|row| row.original == old.original);
                changes.extend(before.changed.iter().filter(gone).map(|old| Change::Delete(old.id)));
                keep(&mut event, &before.event);
                if self.lent.is_some() {
                    event.reminders.clone_from(&before.event.reminders);
                }
                changes.push(Change::Update(checked(event.clone())?));
                stored = before.changed;
            }
            None => changes.push(Change::Add(checked(event.clone())?)),
        }
        let mut seen = HashSet::new();
        for mut row in changed.into_iter().filter(|row| seen.insert(row.original)) {
            row.series_id = Some(event.id);
            changes.push(match stored.iter().find(|old| old.original == row.original) {
                Some(old) => {
                    keep(&mut row, old);
                    if self.lent.is_some() {
                        row.reminders.clone_from(&old.reminders);
                    }
                    Change::Update(checked(row)?)
                }
                None => {
                    if self.lent.is_some() {
                        row.reminders.clone_from(&event.reminders);
                    }
                    Change::Add(checked(like(row, &event))?)
                }
            });
        }
        // A list of dates without a pattern. From now on these are events of their own.
        for row in events {
            changes.push(Change::Add(checked(Row { uid: None, ..like(row, &event) })?));
        }
        come_along(&self.stores.ties, &changes).await?;
        self.calendars.save(self.stores.of(calendar.audience)?, changes).await.map(drop)
    }

    /// An event that another home sees, with everything it does not see.
    async fn whole(&self, calendar: &Calendar, shown: Item) -> Result<Item> {
        let items = self.all_items(calendar).await?;
        let item = items.into_iter().find(|item| item.name == shown.name).ok_or(CalendarError::NotFound)?;
        let is_same = Item { seen_with: shown.seen_with, ..item };
        if is_same.tag() == shown.tag() { Ok(is_same) } else { Err(CalendarError::Conflict) }
    }

    pub async fn delete(&self, calendar: &Calendar, item: Item) -> Result<()> {
        let calendar = self.stores.writable(calendar.id).await?;
        self.stores.of(calendar.audience)?.apply(vec![Change::Delete(item.event.id)]).await
    }

    /// Gives a calendar another name or color.
    pub async fn restyle(&self, calendar: Calendar, name: Option<String>, color: Option<String>) -> Result<()> {
        let mut details = calendar.details;
        details.name = name.unwrap_or(details.name);
        details.color = color.unwrap_or(details.color);
        let edit = EditCalendar { version: calendar.version, details };
        self.calendars.change_calendar(self.viewer, calendar.id, edit).await.map(drop)
    }
}

pub(crate) fn checked(row: Row) -> Result<Row> {
    let details = check_event(row.details())?;
    Ok(Row { title: details.title, ..row })
}

/// Makes a row that was read from a file continue one that is stored, with everything files cannot say.
fn keep(row: &mut Row, stored: &Row) {
    let own_name = stored.uid.is_none() && row.uid.as_deref() == Some(ics::uid(stored).as_str());
    *row = Row {
        id: stored.id,
        version: stored.version,
        created_by: stored.created_by,
        uid: row.uid.take().filter(|_| !own_name),
        ..like(row.clone(), stored)
    };
}

/// Gives a row what files cannot say about it.
pub(crate) fn like(row: Row, other: &Row) -> Row {
    Row {
        color: other.color.clone(),
        icon: other.icon.clone(),
        people: other.people.clone(),
        about: other.about.clone(),
        meeting: other.meeting,
        ..row
    }
}

/// Something out of a calendar that fills itself. It is the same event every time, so that programs do not see
/// everything as new again and again.
fn found_day(day: Occurrence) -> Row {
    let name = format!("{} {} {}", day.calendar, day.when.start().date(), day.title);
    let mut row = Row::new(
        EventDetails {
            calendar: day.calendar,
            title: day.title,
            when: day.when,
            repeat: None,
            location: day.location,
            notes: day.notes,
            color: None,
            icon: None,
            busy: false,
            status: day.status,
            reminders: vec![],
            people: vec![],
            guests: None,
            about: vec![],
            meeting: None,
        },
        None,
    );
    row.id = Uuid::new_v8(hub_dav::digest([&name]).to_be_bytes());
    // The weather of a day has other notes every few hours.
    row.version = i64::from(hub_dav::digest([&row.location, &row.notes]) as u32);
    row.updated_at = Timestamp::UNIX_EPOCH;
    row
}
