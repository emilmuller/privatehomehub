//! What somebody is invited to by mail, in their own calendar. It gets there once they say that they come, and whoever
//! invites them can move it or call it off after that. What the person changed about it themselves stays.

use std::collections::HashMap;

use hub_protocol::{
    Audience,
    calendar::{CalendarContent, CalendarDetails, EventStatus, When},
    colors,
};
use jiff::tz::TimeZone;
use uuid::Uuid;

pub use crate::ics::invited::{Invited, Method, answer, each, invited, on_clocks_of};
use crate::{
    Calendars, Result, Stores, Viewer, check_calendar,
    follow::changes,
    guests::come_along,
    ics::{
        Aspect, differences,
        invited::{events_in, one_of},
    },
    items::{checked, like},
    store::{Change, Row, Store},
};

/// How long before it begins it reminds them, in minutes. What a file says about that is for whoever wrote it.
const REMIND: i32 = 60;
/// What the calendar is called if somebody has none of their own yet.
const FIRST: &str = "Personal";

/// An event that is in a calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub event: Uuid,
    pub calendar: Uuid,
    /// Whether the hub changes it when they answer, or when whoever invites them does. It does not if somebody else at home
    /// has put it into a calendar that they share, or if the calendar is at a service, which looks after that by itself.
    pub is_ours: bool,
    pub when: When,
}

impl Kept {
    fn new(row: &Row, content: &CalendarContent, audience: Audience, viewer: Viewer) -> Self {
        let is_theirs = audience == Audience::Private || row.created_by == Some(viewer.person);
        let is_ours = *content == CalendarContent::Events && is_theirs;
        Self { event: row.id, calendar: row.calendar_id, is_ours, when: row.when() }
    }
}

/// What an answer makes of the event.
fn as_kept(mut row: Row, status: EventStatus) -> Row {
    if row.status != EventStatus::Cancelled {
        row.status = status;
    }
    row.reminders = if row.time_zone.is_some() { vec![REMIND] } else { vec![] };
    row
}

/// Brings together what a new file says and what the person did with the event since the last one, which is `was`. Whoever
/// invites them decides when it is.
fn combine(new: Row, was: Option<&Row>, now: &Row) -> Row {
    let mut row = new;
    row.reminders.clone_from(&now.reminders);
    let theirs = was.map(|was| differences(was, &row)).unwrap_or_default();
    for mine in was.map(|was| differences(was, now)).unwrap_or_default() {
        match mine {
            Aspect::Title => row.title.clone_from(&now.title),
            Aspect::Place => row.location.clone_from(&now.location),
            Aspect::Notes => row.notes.clone_from(&now.notes),
            Aspect::Busy => row.busy = now.busy,
            Aspect::Time if !theirs.contains(&Aspect::Time) => {
                row.set_when(now.when());
                (row.repeat, row.skipped) = (now.repeat.clone(), now.skipped.clone());
            }
            Aspect::Time | Aspect::Status | Aspect::Reminders => {}
        }
    }
    row
}

/// Once somebody shows an event to others, what they see of it is up to that person, and not to whoever writes to them. All
/// that changes by itself is when it is.
fn only_when(store: &Store, row: Row, now: &Row) -> Row {
    if store.audience == Audience::Private {
        return row;
    }
    Row { title: now.title.clone(), location: now.location.clone(), notes: now.notes.clone(), ..row }
}

impl Calendars {
    /// The events with these names that the person can see, by their names. See [`Invited::name`].
    pub async fn named(&self, viewer: Viewer, names: &[String]) -> Result<HashMap<String, Kept>> {
        let stores = self.stores(viewer).await?;
        let calendars = stores.calendars().await?;
        let mut found: HashMap<String, Kept> = HashMap::new();
        for store in stores.all() {
            for row in store.named(names).await? {
                let its = calendars.iter().find(|calendar| calendar.id == row.calendar_id);
                let (Some(name), Some(its)) = (row.uid.clone(), its) else { continue };
                let kept = Kept::new(&row, &its.details.content, store.audience, viewer);
                if kept.is_ours || !found.contains_key(&name) {
                    found.insert(name, kept);
                }
            }
        }
        Ok(found)
    }

    async fn find_named(&self, viewer: Viewer, name: &str) -> Result<Option<Kept>> {
        Ok(self.named(viewer, &[name.to_owned()]).await?.remove(name))
    }

    /// Puts what a file invites to into the calendar, or brings it up to date there. `was` is the file that they answered
    /// before. Says where it is.
    pub async fn keep_invited(
        &self,
        viewer: Viewer,
        file: &str,
        was: Option<&str>,
        status: EventStatus,
        zone: &TimeZone,
    ) -> Result<Kept> {
        let home_zone = zone.iana_name().unwrap_or("UTC");
        let Some(invited) = invited(file, home_zone)? else { return crate::invalid("There is no event in this file") };
        let stores = self.stores(viewer).await?;
        if invited.occurrence.is_some()
            && let Some(series) = self.find_named(viewer, &invited.uid).await?
        {
            if series.is_ours {
                let (store, series) = stores.event(series.event).await?;
                self.change_one(store, series, file, viewer.person, home_zone, status).await?;
            }
            return Ok(series);
        }
        let name = invited.name();
        let known = self.find_named(viewer, &name).await?;
        if let Some(known) = known.as_ref().filter(|known| !known.is_ours) {
            return Ok(known.clone());
        }
        let read = |file: &str| -> Result<Vec<Row>> {
            let mut rows = events_in(file, viewer.person, home_zone)?;
            // A file can have more in it than one invitation.
            let first = rows.iter().find(|row| row.uid.as_deref() == Some(&invited.uid) && row.series_id.is_none());
            let first = first.map(|row| row.id);
            rows.retain(|row| Some(row.id) == first || first.is_some() && row.series_id == first);
            for row in rows.iter_mut().filter(|row| row.series_id.is_none()) {
                row.uid = Some(name.clone());
                if row.location.is_empty() {
                    row.location = invited.link.clone().unwrap_or_default();
                }
            }
            Ok(rows)
        };
        let new: Vec<Row> = read(file)?.into_iter().map(|row| as_kept(row, status)).collect();
        let (store, calendar, stored) = match &known {
            Some(known) => {
                let (store, row) = stores.event(known.event).await?;
                let mut stored = store.exceptions(row.id).await?;
                stored.push(row);
                (store, known.calendar, stored)
            }
            None => {
                let store = stores.private()?;
                (store, own_calendar(&stores, store).await?, vec![])
            }
        };
        // Nobody knows any more what is their own if there is no earlier file.
        let was = was.map(read).transpose()?.unwrap_or_default();
        let same = |rows: &[Row], row: &Row| rows.iter().find(|one| one.original == row.original).cloned();
        let new = new.into_iter().map(|row| match same(&stored, &row) {
            Some(now) => {
                let row = combine(row.clone(), same(&was, &row).map(|was| as_kept(was, status)).as_ref(), &now);
                only_when(store, row, &now)
            }
            None => row,
        });
        let new: Vec<Row> = new.collect();
        self.save(store, changes(calendar, stored, new)).await?;
        self.find_named(viewer, &name).await?.ok_or(crate::CalendarError::NotFound)
    }

    /// Whoever invites them has changed or called off one time of something that repeats.
    async fn change_one(
        &self,
        store: &Store,
        mut series: Row,
        file: &str,
        person: Uuid,
        home_zone: &str,
        status: EventStatus,
    ) -> Result<()> {
        let (original, row) = one_of(file, person, home_zone, &series)?;
        let row = row.map(|row| Row { calendar_id: series.calendar_id, uid: None, ..as_kept(row, status) });
        let row = row.map(|row| only_when(store, row, &series));
        let old = store.exceptions(series.id).await?.into_iter().find(|row| row.original == Some(original));
        let mut all = vec![];
        match (row, old) {
            (Some(row), Some(old)) => {
                let (id, version, created_by) = (old.id, old.version, old.created_by);
                let row = Row { reminders: old.reminders.clone(), uid: old.uid.clone(), ..like(row, &old) };
                all.push(Change::Update(checked(Row { id, version, created_by, ..row })?));
            }
            (Some(row), None) => {
                let row = Row { reminders: series.reminders.clone(), ..row };
                all.push(Change::Add(checked(like(row, &series))?));
            }
            (None, old) => {
                all.extend(old.map(|old| Change::Delete(old.id)));
                if !series.skipped.contains(&original) {
                    series.skipped.push(original);
                    all.push(Change::Update(series));
                }
            }
        }
        come_along(&self.ties, &all).await?;
        self.save(store, all).await.map(drop)
    }

    /// Takes it out of the calendar again, because they do not come or because it does not take place. Says whether it was
    /// there. An invitation to one time of something that repeats only takes out that one.
    pub async fn drop_invited(&self, viewer: Viewer, file: &str, zone: &TimeZone) -> Result<bool> {
        let home_zone = zone.iana_name().unwrap_or("UTC");
        let Some(invited) = invited(file, home_zone)? else { return Ok(false) };
        let stores = self.stores(viewer).await?;
        if let Some(kept) = self.find_named(viewer, &invited.name()).await? {
            if kept.is_ours {
                let (store, row) = stores.event(kept.event).await?;
                self.save(store, vec![Change::Delete(row.id)]).await?;
            }
            return Ok(kept.is_ours);
        }
        if invited.occurrence.is_some()
            && let Some(kept) = self.find_named(viewer, &invited.uid).await?.filter(|kept| kept.is_ours)
        {
            let (store, mut series) = stores.event(kept.event).await?;
            let (original, _) = one_of(file, viewer.person, home_zone, &series)?;
            let exceptions = store.exceptions(series.id).await?;
            let old = exceptions.into_iter().find(|row| row.original == Some(original));
            let mut all: Vec<_> = old.map(|old| Change::Delete(old.id)).into_iter().collect();
            if !series.skipped.contains(&original) {
                series.skipped.push(original);
                all.push(Change::Update(series));
            }
            self.save(store, all).await?;
            return Ok(true);
        }
        Ok(false)
    }
}

/// What comes out of somebody's mail is nobody else's business.
async fn own_calendar(stores: &Stores, store: &Store) -> Result<Uuid> {
    debug_assert_eq!(store.audience, Audience::Private);
    let calendars = store.calendars().await?;
    if let Some(own) = calendars.iter().find(|calendar| calendar.details.content == CalendarContent::Events) {
        return Ok(own.id);
    }
    let all = stores.calendars().await?;
    let details = CalendarDetails {
        name: FIRST.into(),
        description: String::new(),
        color: colors::free(all.iter().map(|calendar| calendar.details.color.as_str())).into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    Ok(store.add_calendar(check_calendar(details)?).await?.id)
}
