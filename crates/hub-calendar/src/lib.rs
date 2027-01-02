//! Calendars: the family's, everyone's own ones, and those of a circle.
//!
//! [`Calendars`] does everything the apps can do, always on behalf of one [`Viewer`]. The web interface and the AI
//! both go through it, so there is a single place that decides who sees what.

mod agenda;
mod dav;
mod follow;
mod guests;
mod homes;
pub mod hosting;
mod ics;
mod import;
pub mod invited;
mod items;
mod linked;
mod meetings;
mod outside;
pub mod plan;
mod provide;
mod routes;
mod series;
mod store;
mod suggest;
mod undo;

pub use guests::moved_in;
pub use homes::between_homes;
pub use hub_dates::describe;
pub use linked::Linked;
pub use provide::{Answer, Asked, Provided, Provider, Providers, Touched};
pub use routes::{AREA, outside_router, router};

use std::{collections::HashMap, sync::Arc};

use futures::future::try_join_all;
use hub_accounts::Accounts;
use hub_dates::{DateError, catalogue, holidays, read::KnownPerson};
use hub_home::{Doer, Home, HomeError, Journal, Preview, PrivateHomes, Reading};
use hub_homes::{Homes, HomesError};
use hub_internet::Internet;
use hub_live::Live;
use hub_protocol::{
    Audience, Reader,
    attachments::ChangeAttachments,
    calendar::{
        Agenda, AgendaRequest, Calendar, CalendarContent, CalendarDetails, DeleteEvent, EditCalendar, EditEvent, Event,
        EventDetails, EventDraft, NewCalendar, NewEvent, ProviderAbout, ReadText, SpecialDay, TouchProvided,
    },
    colors,
};
use jiff::{civil::Date, tz::TimeZone};
use serde_json::Value;
use uuid::Uuid;

use linked::reader;
use series::{Edit, Series};
use store::{Change, Row, Store};
use undo::TakesBack;

#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    #[error("there is no such calendar or event")]
    NotFound,
    #[error("someone else changed this in the meantime")]
    Conflict,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Date(#[from] DateError),
    #[error("the view of this live calendar has unexpected columns: {0}")]
    LiveView(serde_json::Error),
    #[error(transparent)]
    Account(#[from] hub_accounts::Error),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    Contacts(#[from] hub_contacts::ContactsError),
    #[error(transparent)]
    Attachments(#[from] hub_attachments::AttachmentsError),
    #[error(transparent)]
    Homes(#[from] HomesError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, CalendarError>;

fn invalid<T>(what: impl Into<String>) -> Result<T> {
    Err(CalendarError::Invalid(what.into()))
}

/// Whose calendars to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    /// The account, which decides what is visible.
    pub user: Uuid,
    pub person: Uuid,
}

#[derive(Clone)]
pub struct Calendars {
    family: Home,
    private: PrivateHomes,
    homes: Homes,
    internet: Internet,
    providers: Providers,
    linked: Linked,
    undos: undo::Undos,
    accounts: Accounts,
    live: Live,
    journal: Journal,
    worker: outside::Worker,
}

/// What one person can see.
struct Stores {
    family: Store,
    /// Their own and that of their circles.
    own: Vec<Store>,
    providers: Providers,
    linked: Linked,
}

impl Stores {
    fn all(&self) -> impl Iterator<Item = &Store> {
        std::iter::once(&self.family).chain(&self.own)
    }

    /// The same in the order in which to look for something by its id, see [`PrivateHomes::everywhere`].
    fn for_one(&self) -> impl Iterator<Item = &Store> {
        self.own.iter().chain([&self.family])
    }

    /// Whoever is not in a circle does not hear that there is one.
    fn of(&self, audience: Audience) -> Result<&Store> {
        self.all().find(|store| store.audience == audience).ok_or(CalendarError::NotFound)
    }

    fn private(&self) -> Result<&Store> {
        self.of(Audience::Private)
    }

    async fn calendars(&self) -> Result<Vec<Calendar>> {
        Ok(try_join_all(self.all().map(Store::calendars)).await?.concat())
    }

    async fn calendar(&self, id: Uuid) -> Result<Calendar> {
        let found = try_join_all(self.for_one().map(|store| store.calendar(id))).await?;
        found.into_iter().flatten().next().ok_or(CalendarError::NotFound)
    }

    /// Where to look for what a live calendar shows. One for everyone at home also shows `viewer` what the same view
    /// finds in what is theirs, such as the birthdays of contacts that only they know. Where they have a calendar of
    /// its own for that view, that one shows it.
    async fn behind(
        &self,
        calendar: &Calendar,
        view: &str,
        all: &HashMap<Uuid, Calendar>,
        viewer: Option<Viewer>,
    ) -> Result<Vec<&Store>> {
        let mut found = vec![self.of(calendar.audience)?];
        if calendar.audience != Audience::Home || viewer.is_none() {
            return Ok(found);
        }
        let shows =
            |other: &Calendar| matches!(&other.details.content, CalendarContent::Live { view: its } if its == view);
        for store in &self.own {
            let has_own = all.values().any(|other| other.audience == store.audience && shows(other));
            if !has_own && store.has_view(view).await? {
                found.push(store);
            }
        }
        Ok(found)
    }

    async fn names_from_elsewhere(&self) -> Result<std::collections::HashSet<String>> {
        let names = try_join_all(self.all().map(Store::names_from_elsewhere)).await?;
        Ok(names.into_iter().flatten().collect())
    }

    /// A calendar that people can put events into.
    async fn writable(&self, id: Uuid) -> Result<Calendar> {
        let calendar = self.calendar(id).await?;
        match &calendar.details.content {
            content if content.can_change() => Ok(calendar),
            CalendarContent::Connected { service, .. } => {
                invalid(format!("You can only view this calendar from {service}"))
            }
            CalendarContent::Shared { .. } => {
                invalid("You can only view this calendar. The home it belongs to can let you edit it")
            }
            CalendarContent::Followed { .. } => {
                invalid("This calendar is managed by someone else. It can only be changed there")
            }
            _ => invalid("This calendar updates automatically. Select another calendar for the event"),
        }
    }

    async fn event(&self, id: Uuid) -> Result<(&Store, Row)> {
        for store in self.for_one() {
            if let Some(row) = store.event(id).await? {
                return Ok((store, row));
            }
        }
        Err(CalendarError::NotFound)
    }
}

/// What is on, for whoever sees all of this, such as the AI of the person they belong to.
pub struct Overview {
    /// All that were looked at, also those with nothing in them.
    pub calendars: Vec<Calendar>,
    pub agenda: Agenda,
    pub people: Vec<KnownPerson>,
}

/// What whoever asks for an [`Overview`] can see besides the calendars of the family.
#[derive(Default)]
pub struct Own {
    /// What only they see, and what their circles see. Without any, there is only what the whole family can see.
    pub homes: Vec<(Audience, Home)>,
    /// Whom they belong to, if it is a person.
    pub viewer: Option<Viewer>,
}

/// Looks through the calendars of the family, and the others that are to be shown. Without any in the request, it is all
/// that `matter` to whoever asks.
pub async fn overview(
    family: Home,
    own: Own,
    (providers, linked): (Providers, Linked),
    mut request: AgendaRequest,
    matter: impl Fn(&Calendar) -> bool,
) -> Result<Overview> {
    let own_stores = own.homes.into_iter().map(|(audience, home)| Store::new(home, audience)).collect();
    let stores = Stores { family: Store::new(family, Audience::Home), own: own_stores, providers, linked };
    let calendars = stores.calendars().await?;
    let is_there = |id: &Uuid| calendars.iter().any(|calendar| calendar.id == *id);
    if let Some(unknown) = request.calendars.iter().find(|id| !is_there(id)) {
        return invalid(format!("There is no calendar {unknown}"));
    }
    if request.calendars.is_empty() {
        request.calendars = calendars.iter().filter(|calendar| matter(calendar)).map(|calendar| calendar.id).collect();
    }
    let agenda = match request.calendars.is_empty() {
        true => Agenda::default(),
        false => agenda::agenda(&stores, own.viewer, &request, &Reader::default()).await?,
    };
    Ok(Overview { calendars, agenda, people: stores.family.known_people().await? })
}

/// Puts the tables of the calendar into the hub's database.
pub async fn furnish(home: &Home) -> Result<()> {
    store::TABLES.furnish(home).await?;
    home.leave_out_of_search(NOT_FOUND).await?;
    home.leave_out_of_changes(&["offered_calendars"]).await?;
    // It looks these up again when it needs them.
    Ok(home.follows_elsewhere(&["offered_calendars"], &[]).await?)
}

/// Gives people their first calendars.
pub async fn move_in(home: &Home, audience: Audience) -> Result<()> {
    if home.is_new_to("calendar").await? {
        Store::new(home.clone(), audience).add_first_calendars().await?;
    }
    Ok(())
}

/// What nobody looks for, or what only this program understands.
const NOT_FOUND: &[(&str, &[&str])] = &[
    ("calendars", &["color", "icon", "content", "version"]),
    ("events", &["color", "icon", "skipped", "busy", "status", "reminders", "uid", "file", "version", "meeting"]),
    ("followed_calendars", &["*"]),
    ("imported_events", &["*"]),
    ("offered_calendars", &["*"]),
    ("connected_calendars", &["*"]),
    ("connected_events", &["*"]),
];

impl Calendars {
    pub fn new(
        family: Home,
        private: PrivateHomes,
        homes: Homes,
        internet: Internet,
        (providers, linked): (Providers, Linked),
        accounts: Accounts,
        live: Live,
        journal: Journal,
    ) -> Self {
        let (undos, worker) = Default::default();
        Self { family, private, homes, internet, providers, linked, undos, accounts, live, journal, worker }
    }

    async fn stores(&self, viewer: Viewer) -> Result<Stores> {
        let own = self.private.reach(viewer.user, viewer.person).await?.into_iter();
        Ok(Stores {
            family: Store::new(self.family.clone(), Audience::Home),
            own: own.map(|(audience, own)| Store::new(own.home, audience)).collect(),
            providers: self.providers.clone(),
            linked: self.linked.clone(),
        })
    }

    pub async fn calendars(&self, viewer: Viewer) -> Result<Vec<Calendar>> {
        let read = self.calendars_of(viewer);
        Reading::of("calendars of somebody", [viewer.user, viewer.person], read).await.map(Arc::unwrap_or_clone)
    }

    async fn calendars_of(&self, viewer: Viewer) -> Result<Vec<Calendar>> {
        let stores = self.stores(viewer).await?;
        let (offers, silent) = self.providers.about(viewer).await;
        // They are there from then on, whatever is shown to whoever asks first, who has nothing to do with it either.
        Doer::nobody(Preview::none(Box::pin(take_offers(&stores, &offers)))).await?;
        let mut calendars = stores.calendars().await?;
        // What filled it is gone, such as a screen that somebody deleted. It comes back together with that.
        calendars.retain(|calendar| match &calendar.details.content {
            CalendarContent::Provided { by, .. } if by.contains(':') => {
                offers.iter().any(|about| about.id == *by) || silent.iter().any(|part| by.starts_with(part))
            }
            _ => true,
        });
        for calendar in &mut calendars {
            if let CalendarContent::Provided { by, .. } = &calendar.details.content {
                calendar.to_add = offers.iter().find(|about| about.id == *by).and_then(|about| about.to_add.clone());
            }
        }
        Ok(calendars)
    }

    /// Ticks off, moves or adds something in a calendar that another part of the hub fills.
    pub async fn touch(&self, viewer: Viewer, calendar: Uuid, touch: TouchProvided) -> Result<()> {
        let calendar = self.stores(viewer).await?.calendar(calendar).await?;
        let CalendarContent::Provided { by, .. } = calendar.details.content else {
            return invalid("In this calendar, only events can be changed");
        };
        let zone = hub_dates::time_zone(&touch.time_zone)?;
        let TouchProvided { with, title, when, repeat, .. } = touch;
        self.providers.touch(&Touched { viewer, by, with, title, when, repeat, zone }).await
    }

    pub async fn add_calendar(&self, viewer: Viewer, new: NewCalendar) -> Result<Calendar> {
        if let CalendarContent::Connected { .. } = new.details.content {
            return invalid("Sign in to the calendar's account first");
        }
        if let CalendarContent::Shared { .. } = new.details.content {
            return invalid("Ask the other home to share this calendar");
        }
        let stores = self.stores(viewer).await?;
        let store = stores.of(new.audience)?;
        let (details, found) = self.read_first(None, new.details).await?;
        self.check_provider(&details.content)?;
        let mut details = check_calendar(details)?;
        if new.audience == Audience::Home && details.people.is_empty() && details.content.has_events() {
            details.people = named_in(&details.name, &store.known_people().await?);
        }
        let calendar = store.add_calendar(details).await?;
        self.fill(store, &calendar, found).await?;
        Ok(calendar)
    }

    pub async fn change_calendar(&self, viewer: Viewer, id: Uuid, edit: EditCalendar) -> Result<Calendar> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.calendar(id).await?;
        follow::may_become(&calendar.details.content, &edit.details.content)?;
        let (details, found) = self.read_first(Some(&calendar), edit.details).await?;
        self.check_provider(&details.content)?;
        let store = stores.of(calendar.audience)?;
        if matches!(calendar.details.content, CalendarContent::Connected { .. })
            && details.content != calendar.details.content
        {
            self.disconnect(id).await?;
        }
        let calendar = store.change_calendar(id, edit.version, check_calendar(details)?).await?;
        self.fill(store, &calendar, found).await?;
        Ok(calendar)
    }

    fn check_provider(&self, content: &CalendarContent) -> Result<()> {
        match content {
            CalendarContent::Provided { by, options } => self.providers.check(by, options),
            _ => Ok(()),
        }
    }

    /// The parts of the hub that can fill a calendar.
    pub async fn providers(&self, viewer: Viewer) -> Vec<ProviderAbout> {
        self.providers.with_options(viewer).await
    }

    /// Reads a calendar from the internet before it is saved, so that a wrong address is noticed right away. Without a
    /// name, it gets the one it has there.
    async fn read_first(
        &self,
        before: Option<&Calendar>,
        mut details: CalendarDetails,
    ) -> Result<(CalendarDetails, Option<follow::Found>)> {
        if let CalendarContent::Followed { address } = &mut details.content {
            *address = follow::tidy(address);
        }
        let Some(address) = follow::new_address(before, &details.content) else { return Ok((details, None)) };
        let found = self.look(address, &follow::Seen::default()).await?;
        if let (Some(found), true) = (&found, details.name.trim().is_empty()) {
            // Whatever is wrong with it there should not be a problem here.
            let name = found.file.name.as_deref().map(|name| name.chars().take(60).collect::<String>());
            details.name = name.unwrap_or_else(|| "From the internet".into());
        }
        Ok((details, found))
    }

    async fn fill(&self, store: &Store, calendar: &Calendar, found: Option<follow::Found>) -> Result<()> {
        match (&calendar.details.content, found) {
            (CalendarContent::Followed { address }, Some(found)) => {
                follow::take_over(store, &self.linked, calendar.id, address, found).await
            }
            _ => Ok(()),
        }
    }

    pub async fn delete_calendar(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.calendar(id).await?;
        if let CalendarContent::Connected { .. } = calendar.details.content {
            self.disconnect(id).await?;
        }
        if let CalendarContent::Shared { .. } = calendar.details.content {
            // They still share it, so it can come back.
            self.homes.hide(id, true).await?;
        }
        stores.of(calendar.audience)?.delete_calendar(id).await
    }

    /// Everybody at home, and when they were born where the hub knows.
    pub async fn people(&self, viewer: Viewer) -> Result<Vec<KnownPerson>> {
        self.stores(viewer).await?.family.known_people().await
    }

    /// Everything to show between two days.
    pub async fn agenda(&self, viewer: Viewer, request: &AgendaRequest) -> Result<Agenda> {
        self.agenda_for(viewer, request, &Reader::default()).await
    }

    /// The same for somebody whose app says how they write times and amounts.
    pub async fn agenda_for(&self, viewer: Viewer, request: &AgendaRequest, reader: &Reader) -> Result<Agenda> {
        self.worker.somebody_looks();
        agenda::agenda(&self.stores(viewer).await?, Some(viewer), request, reader).await
    }

    pub async fn event(&self, viewer: Viewer, id: Uuid) -> Result<Event> {
        let stores = self.stores(viewer).await?;
        let (_, row) = stores.event(id).await?;
        stores.shown(&[row]).await?.pop().ok_or(CalendarError::NotFound)
    }

    /// Who has added these events, as far as somebody has.
    pub async fn added_by(&self, viewer: Viewer, events: &[Uuid]) -> Result<HashMap<Uuid, Uuid>> {
        if events.is_empty() {
            return Ok(HashMap::new());
        }
        let stores = self.stores(viewer).await?;
        let found = try_join_all(stores.all().map(|store| store.added_by(events))).await?;
        Ok(found.into_iter().flatten().collect())
    }

    pub async fn search(&self, viewer: Viewer, text: &str) -> Result<Vec<Event>> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(vec![]);
        }
        let stores = self.stores(viewer).await?;
        let mut found = try_join_all(stores.all().map(|store| store.search(text))).await?.concat();
        found.extend(stores.events_with(text).await?);
        found.sort_by_key(|row| (std::cmp::Reverse(row.starts), row.id));
        found.dedup_by_key(|row| row.id);
        stores.shown(&found).await
    }

    /// `zone` is where the person is, which decides the day of a full moon.
    pub async fn add_event(&self, viewer: Viewer, event: impl Into<NewEvent>, zone: &TimeZone) -> Result<Event> {
        let NewEvent { details, attachments } = event.into();
        let stores = self.stores(viewer).await?;
        let calendar = stores.writable(details.calendar).await?;
        let guests = details.guests.clone().unwrap_or_default();
        let mut row = Row::new(check_event(details)?, Some(viewer.person));
        if let Some(repeat) = &row.repeat {
            let (when, repeat) = hub_dates::tidy_rule(&row.when(), repeat, zone)?;
            row.set_when(when);
            row.repeat = Some(repeat);
        }
        let (id, store) = (row.id, stores.of(calendar.audience)?);
        let coming = stores.coming(id, &guests).await?;
        let attachments = ChangeAttachments::add(attachments);
        self.linked.attachments.check(&reader(viewer), &attachments).await?;
        store.change(vec![Change::Add(row)]).await?;
        self.let_come(&stores, viewer, &coming).await?;
        stores.attach(&reader(viewer), Some(viewer.user), id, &attachments).await?;
        stores.shown_from(store, id).await
    }

    pub async fn change_event(&self, viewer: Viewer, id: Uuid, edit: EditEvent, zone: &TimeZone) -> Result<Event> {
        let stores = self.stores(viewer).await?;
        let (source, opened) = stores.event(id).await?;
        if opened.version != edit.version {
            return Err(CalendarError::Conflict);
        }
        stores.writable(opened.calendar_id).await?;
        let details = check_event(edit.details)?;
        let calendar = stores.writable(details.calendar).await?;
        let (series, original) = series_of(source, opened, edit.original).await?;
        let before = Series { event: series.event.clone(), exceptions: series.exceptions.clone() };
        let (undo, guests, attachments) = (edit.undo, details.guests.clone(), edit.attachments);
        self.linked.attachments.check(&reader(viewer), &attachments).await?;
        let edit = Edit { scope: edit.scope, original, details };
        let (shown, mut changes) = series.edit(edit, zone)?;
        let is_there =
            |row: &Row| row.id == before.event.id || before.exceptions.iter().any(|other| other.id == row.id);
        for change in &changes {
            // Whoever comes every time also comes to the one that is on its own from now on, and it has the same attachments.
            if let Change::Add(row) = change
                && !is_there(row)
            {
                stores.bring_linked(viewer.person, before.event.id, row.id, row.series_id.is_some()).await?;
            }
        }
        let coming = match guests {
            Some(guests) => Some(stores.coming(shown, &guests).await?),
            None => None,
        };
        // Who comes can be all that is different. Whoever cannot see them does not have to wonder what it is.
        let is_same = |row: &Row| *row == before.event || before.exceptions.contains(row);
        changes.retain(|change| !matches!(change, Change::Update(row) if is_same(row)));

        let target = stores.of(calendar.audience)?;
        let (back, before) = if target.audience == source.audience {
            (target.change(changes).await?, None)
        } else {
            let (arrive, leave) = move_between(before, changes, calendar.id);
            let (left, arrived) = source.hand_over(&leave, target, &arrive).await?;
            (arrived, Some((source.audience, left)))
        };
        if let Some(coming) = &coming {
            self.let_come(&stores, viewer, coming).await?;
        }
        let attached = stores.attach(&reader(viewer), Some(viewer.user), shown, &attachments).await?;
        let back = TakesBack { audience: target.audience, back, before, guests: coming, attached };
        self.undos.keep(viewer.user, undo, back);
        stores.shown_from(target, shown).await
    }

    pub async fn delete_event(&self, viewer: Viewer, id: Uuid, delete: DeleteEvent, zone: &TimeZone) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let (store, opened) = stores.event(id).await?;
        stores.writable(opened.calendar_id).await?;
        let (series, original) = series_of(store, opened, delete.original).await?;
        let back = store.change(series.delete(delete.scope, original, zone)?).await?;
        let back = TakesBack { audience: store.audience, back, before: None, guests: None, attached: Vec::new() };
        self.undos.keep(viewer.user, delete.undo, back);
        Ok(())
    }

    /// Reads an event written in plain English. Nothing is saved. `household` is everyone who has calendars here.
    pub async fn read(&self, viewer: Viewer, typed: &ReadText, household: &[Uuid]) -> Result<EventDraft> {
        let stores = self.stores(viewer).await?;
        let mut people: Vec<KnownPerson> = stores.family.known_people().await?;
        let contacts = stores.contacts(None).await?;
        people.extend(contacts.iter().map(|contact| KnownPerson {
            id: contact.id,
            name: contact.name.clone(),
            birthday: contact.birthday,
            is_contact: true,
        }));
        let mut draft = hub_dates::read::read_event(typed, &people)?;
        for guest in &mut draft.guests {
            let contact = contacts.iter().find(|contact| contact.id == guest.contact);
            guest.audience = contact.map_or(Audience::Private, |contact| contact.audience);
        }
        let mut before = Vec::new();
        // What several of them do together goes where all of them can see it, even if one keeps such things private
        // otherwise.
        let together = draft.people.iter().filter(|person| **person != viewer.person && household.contains(person));
        // The title names whoever comes. If somebody does it without the others, it only goes where everyone knows them.
        let is_alone = together.clone().next().is_none();
        let knows_all = |place| draft.guests.iter().all(|guest| Audience::is_within(place, guest.audience));
        for store in stores.all().filter(|store| !is_alone || knows_all(store.audience)) {
            let is_for_all = match store.audience {
                Audience::Home => true,
                Audience::Private => is_alone,
                Audience::Circle(id) => {
                    let circle = self.private.circles().for_person(id, viewer.person);
                    circle.is_some_and(|circle| together.clone().all(|person| circle.people.contains(person)))
                }
            };
            if is_for_all {
                before.extend(store.latest().await?);
            }
        }
        draft.calendar = suggest::calendar(&draft.title, &draft.people, &before);
        if draft.calendar.is_none() && is_alone && !knows_all(Audience::Home) {
            let own = stores.private()?.calendars().await?;
            draft.calendar = own.iter().find(|calendar| calendar.details.content.can_change()).map(|own| own.id);
        }
        Ok(draft)
    }

    /// Gives a person a birthday, which then shows up in the live calendar for birthdays, or takes it away.
    pub async fn set_birthday(&self, viewer: Viewer, person: Uuid, birthday: Option<Date>) -> Result<()> {
        self.stores(viewer).await?.family.set_birthday(person, birthday).await
    }

    /// The calendar as a file that other calendar programs understand.
    pub async fn export(&self, viewer: Viewer, calendar: Uuid, zone: &TimeZone) -> Result<String> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.calendar(calendar).await?;
        if !calendar.details.content.has_events() {
            return invalid("This calendar updates automatically, so it can't be exported");
        }
        let rows = stores.of(calendar.audience)?.events_of(calendar.id).await?;
        ics::write(&calendar.details.name, &rows, zone)
    }
}

/// The days of the catalogue with the next times they happen.
pub fn special_days(from: Date, zone: &TimeZone) -> Vec<SpecialDay> {
    catalogue::all().iter().map(|day| day.info(from, zone)).collect()
}

/// The whole series an event belongs to, and which occurrence of it was meant.
async fn series_of(
    store: &Store,
    opened: Row,
    original: Option<jiff::civil::DateTime>,
) -> Result<(Series, Option<jiff::civil::DateTime>)> {
    let (event, original) = match opened.series_id {
        Some(series) => (store.event(series).await?.ok_or(CalendarError::NotFound)?, opened.original),
        None => (opened, original),
    };
    let exceptions = if event.repeat.is_some() { store.exceptions(event.id).await? } else { vec![] };
    Ok((Series { event, exceptions }, original))
}

/// Divides changes between two groups of people, for an event that moves from the calendar of the family to a private one or
/// back. Returns what to do where it goes, and what to do where it was.
fn move_between(before: Series, changes: Vec<Change>, target: Uuid) -> (Vec<Change>, Vec<Change>) {
    let stored = |id: Uuid| before.event.id == id || before.exceptions.iter().any(|row| row.id == id);
    let whole_series = changes.iter().any(
        |change| matches!(change, Change::Add(row) | Change::Update(row) if row.calendar_id == target && row.id == before.event.id),
    );
    let new_series = changes.iter().find_map(|change| match change {
        Change::Add(row) if row.calendar_id == target && row.repeat.is_some() => Some(row.id),
        _ => None,
    });
    let (mut arrive, mut leave) = (vec![], vec![]);
    let mut series = before.event.clone();
    for change in changes {
        match change {
            Change::Add(mut row) | Change::Update(mut row) if row.calendar_id == target => {
                if stored(row.id) {
                    leave.push(Change::Delete(row.id));
                }
                let comes_along = whole_series || row.series_id.is_some_and(|id| Some(id) == new_series);
                if let (Some(original), false) = (row.original, comes_along) {
                    // Its series stays behind and has to leave out this occurrence from now on.
                    series.skipped.push(original);
                    (row.series_id, row.original) = (None, None);
                }
                row.version = 1;
                arrive.push(Change::Add(row));
            }
            Change::Update(row) if row.id == series.id => {
                let skipped = std::mem::take(&mut series.skipped);
                series = row;
                series.skipped.extend(skipped);
                series.skipped.sort_unstable();
                series.skipped.dedup();
            }
            other => leave.push(other),
        }
    }
    if !whole_series && series != before.event {
        leave.push(Change::Update(series));
    }
    (arrive, leave)
}

/// Adds the calendars that fill themselves and have not been offered here before.
async fn take_offers(stores: &Stores, offers: &[ProviderAbout]) -> Result<()> {
    let is_offered_to = |store: &&Store| offers.iter().any(|about| about.offer == Some(store.audience));
    let offered = async |store: &Store| -> Result<_> { Ok((store.audience, store.offered().await?)) };
    let known = try_join_all(stores.all().filter(is_offered_to).map(offered)).await?;
    let known: HashMap<Audience, _> = known.into_iter().collect();
    for (offer, audience) in offers.iter().filter_map(|about| Some((about, about.offer?))) {
        // Somebody may have been taken out of a circle in this very moment.
        let Ok(store) = stores.of(audience) else { continue };
        let name = known.get(&audience).and_then(|known| known.get(&offer.id));
        if name.is_some_and(|name| name.as_ref() == Some(&offer.name)) {
            continue;
        }
        if store.is_first_offer(&offer.id, &offer.name).await? {
            let there = stores.calendars().await?;
            let details = CalendarDetails {
                name: offer.name.clone(),
                description: String::new(),
                color: colors::free(there.iter().map(|calendar| calendar.details.color.as_str())).into(),
                icon: Some(offer.icon.clone()).filter(|icon| !icon.is_empty()),
                people: vec![],
                content: CalendarContent::Provided { by: offer.id.clone(), options: Value::Null },
            };
            store.add_calendar(check_calendar(details)?).await?;
        }
    }
    Ok(())
}

fn check_color(color: &str) -> Result<()> {
    let digits = color.strip_prefix('#').unwrap_or_default();
    if digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        invalid("A color must look like #0088FF")
    }
}

/// Written in the one way that all apps know, so that they can look it up.
fn check_icon(icon: Option<String>) -> Result<Option<String>> {
    match icon.filter(|icon| !icon.is_empty()) {
        None => Ok(None),
        Some(icon) => match hub_emoji::find(&icon) {
            Some(emoji) => Ok(Some(emoji.as_str().into())),
            None => invalid("An icon must be one emoji, such as ⚽"),
        },
    }
}

/// Who a calendar is about by its name, such as Alice in `Alice's work`. Whoever adds it can say something else.
fn named_in(calendar: &str, people: &[KnownPerson]) -> Vec<Uuid> {
    let words: Vec<String> = calendar
        .to_lowercase()
        .split(|letter: char| letter.is_whitespace() || ",&+/()".contains(letter))
        .map(|word| word.trim_end_matches(['\'', '’']).to_owned())
        .collect();
    let is_named = |person: &&KnownPerson| {
        let Some(name) = person.name.to_lowercase().split_whitespace().next().map(str::to_owned) else { return false };
        let forms = ["'s", "’s", "s"].map(|ending| format!("{name}{ending}"));
        words.iter().any(|word| *word == name || forms.contains(word))
    };
    people.iter().filter(is_named).map(|person| person.id).collect()
}

fn check_calendar(details: CalendarDetails) -> Result<CalendarDetails> {
    check_color(&details.color)?;
    match &details.content {
        CalendarContent::Holidays { country: None, region: Some(_), .. } => {
            return invalid("A region needs a country");
        }
        CalendarContent::Holidays { country: Some(country), region, kind }
            if !holidays::exists(country, region.as_deref(), kind.as_deref()) =>
        {
            return invalid("Holidays for this country or region aren't available");
        }
        CalendarContent::SpecialDays { days } => {
            if let Some(unknown) = days.iter().find(|id| catalogue::get(id).is_none()) {
                return invalid(format!("There is no special day {unknown}"));
            }
        }
        // Without the prefix, any table of the database could be opened as if it were a calendar.
        CalendarContent::Live { view } if !view.starts_with("calendar_") => {
            return invalid("The name of a view for a calendar starts with calendar_");
        }
        _ => {}
    }
    let name = hub_protocol::clean_name(&details.name);
    let name = name.map_err(|error| CalendarError::Invalid(format!("The name {error}")))?;
    Ok(CalendarDetails { name, icon: check_icon(details.icon)?, ..details })
}

fn check_event(details: EventDetails) -> Result<EventDetails> {
    const LONG: usize = 50_000;
    if let Some(color) = &details.color {
        check_color(color)?;
    }
    if details.title.chars().count() > 500 {
        return invalid("The title is too long. Move some of it to the notes");
    }
    if details.notes.len() > LONG || details.location.len() > LONG {
        return invalid("The notes or the location are too long");
    }
    if details.reminders.len() > 20
        || details.people.len() > 500
        || details.guests.as_ref().is_some_and(|all| all.len() > 500)
    {
        return invalid("This event has too much text");
    }
    hub_dates::check_when(&details.when)?;
    if let Some(repeat) = &details.repeat {
        hub_dates::check_repeat(&details.when, repeat)?;
    }
    Ok(EventDetails { title: details.title.trim().into(), icon: check_icon(details.icon)?, ..details })
}
