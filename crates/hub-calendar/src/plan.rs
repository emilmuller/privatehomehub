//! Changes to events for whoever makes them in their own way, such as the AI. It asks first who may see something, looks
//! at what a change leads to, and writes down how to undo it. So this only says what would change, as statements.

use hub_home::Home;
use hub_index::Reader;
use hub_protocol::{
    Audience,
    attachments::ChangeAttachments,
    calendar::{Calendar, EventDetails, Guest, Scope},
    contacts::Contact,
};
use jiff::{civil::DateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    Linked, Providers, Result, Stores, check_event, invalid,
    series::Edit,
    series_of,
    store::{Change, Row, Store, written},
};

/// The databases that somebody can see.
pub struct Planner(Stores);

/// Which event, and which of its occurrences.
#[derive(Debug, Clone, Copy)]
pub struct Which {
    pub id: Uuid,
    /// When it would have started by the rule of its event.
    pub original: Option<DateTime>,
    pub scope: Scope,
}

/// What would change in one of the databases.
#[derive(Debug)]
pub struct Planned {
    pub calendar: Calendar,
    /// The event to show afterwards.
    pub event: Uuid,
    /// How it looks afterwards, or what is deleted.
    pub details: EventDetails,
    pub statements: Vec<String>,
    /// New events, after the one that they were a part of. Whoever came to that one still does.
    apart: Vec<(Uuid, Uuid, bool)>,
}

impl Planned {
    fn new(calendar: Calendar, event: Uuid, details: EventDetails, changes: &[Change]) -> Self {
        Self { calendar, event, details, statements: changes.iter().flat_map(written).collect(), apart: vec![] }
    }
}

impl Planner {
    pub async fn new(family: Home, own: Vec<(Audience, Home)>, linked: Linked) -> Result<Self> {
        let own = own.into_iter().map(|(audience, home)| Store::open(home, audience));
        let family = Store::open(family, Audience::Home).await?;
        let own = futures::future::try_join_all(own).await?;
        Ok(Self(Stores { family, own, providers: Providers::default(), linked }))
    }

    /// The contacts that they can see.
    pub async fn contacts(&self) -> Result<Vec<Contact>> {
        self.0.contacts(None).await
    }

    /// Those that people can put events into.
    pub async fn calendars(&self) -> Result<Vec<Calendar>> {
        let all = self.0.calendars().await?.into_iter();
        Ok(all.filter(|calendar| calendar.details.content.can_change()).collect())
    }

    /// `by` is the person who adds it, if it is one. The contacts among the guests have to be those that they can see.
    pub async fn add(&self, details: EventDetails, by: Option<Uuid>, zone: &TimeZone) -> Result<Planned> {
        let calendar = self.0.writable(details.calendar).await?;
        let guests = details.guests.clone();
        let mut row = Row::new(check_event(details)?, by);
        if let Some(repeat) = &row.repeat {
            let (when, repeat) = hub_dates::tidy_rule(&row.when(), repeat, zone)?;
            row.set_when(when);
            row.repeat = Some(repeat);
        }
        let (id, details) = (row.id, EventDetails { guests, ..row.details() });
        Ok(Planned::new(calendar, id, details, &[Change::Add(row)]))
    }

    /// `edit` gets the event as it is now and returns how it should be.
    pub async fn change(
        &self,
        Which { id, original, scope }: Which,
        zone: &TimeZone,
        edit: impl FnOnce(EventDetails) -> Result<EventDetails>,
    ) -> Result<Planned> {
        let (store, opened) = self.0.event(id).await?;
        self.0.writable(opened.calendar_id).await?;
        let (series, original) = series_of(store, opened, original).await?;
        let details = check_event(edit(series.shown(original, zone)?)?)?;
        let calendar = self.0.writable(details.calendar).await?;
        if calendar.audience != store.audience {
            return invalid("Other people see that calendar. Add the event there, and then delete it here");
        }
        let guests = self.0.guests(&[series.event.id]).await?.remove(&series.event.id);
        let details = EventDetails { guests, ..details };
        let whole = series.event.id;
        let (event, changes) = series.edit(Edit { scope, original, details: details.clone() }, zone)?;
        let apart = changes.iter().filter_map(|change| match change {
            Change::Add(row) => Some((whole, row.id, row.series_id.is_some())),
            _ => None,
        });
        let apart = apart.collect();
        Ok(Planned { apart, ..Planned::new(calendar, event, details, &changes) })
    }

    pub async fn delete(&self, Which { id, original, scope }: Which, zone: &TimeZone) -> Result<Planned> {
        let (store, opened) = self.0.event(id).await?;
        let calendar = self.0.writable(opened.calendar_id).await?;
        let (series, original) = series_of(store, opened, original).await?;
        let details = series.shown(original, zone)?;
        Ok(Planned::new(calendar, id, details, &series.delete(scope, original, zone)?))
    }

    /// Makes sure that the people in it are known where it goes, and says which contacts come, for `by`. Call it before the
    /// statements run.
    pub async fn prepare(&self, planned: &Planned, by: Option<Uuid>) -> Result<()> {
        let by = by.unwrap_or_default();
        for (from, to, is_part) in &planned.apart {
            self.0.bring_linked(by, *from, *to, *is_part).await?;
        }
        let guests: Vec<Uuid> = planned.details.guests.iter().flatten().map(|guest: &Guest| guest.contact).collect();
        self.0.linked.ties.change(planned.event, &guests, &[], by).await?;
        let people: Vec<Uuid> = planned.details.people.iter().map(|one| one.person).collect();
        self.0.of(planned.calendar.audience)?.know_people(&self.0.family.home, &people).await
    }

    /// Attaches something to an event and removes something from it, also for those times of it that are different. The event
    /// is there by now, so this comes after the statements. Returns what undoes it, for each event that is different now.
    pub async fn attach(
        &self,
        reader: &Reader,
        user: Option<Uuid>,
        event: Uuid,
        change: &ChangeAttachments,
    ) -> Result<Vec<(Uuid, ChangeAttachments)>> {
        let mut attached = self.0.attach(reader, user, event, change).await?;
        attached.retain(|(_, back)| !back.is_empty());
        Ok(attached)
    }
}
