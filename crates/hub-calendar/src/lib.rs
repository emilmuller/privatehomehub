//! Calendars: the family's in the home database, everyone's own ones in their private database.
//!
//! [`Calendars`] does everything the apps can do, always on behalf of one [`Viewer`]. The web interface and the AI
//! both go through it, so there is a single place that decides who sees what.

mod agenda;
mod ics;
mod routes;
mod series;
mod store;
mod suggest;

pub use routes::{AREA, outside_router, router};

use hub_dates::{DateError, catalogue, holidays, read::KnownPerson};
use hub_home::{Home, HomeError, PrivateHomes};
use hub_protocol::calendar::{
    Agenda, AgendaRequest, Audience, Calendar, CalendarContent, CalendarDetails, DeleteEvent, EditCalendar, EditEvent,
    Event, EventDetails, EventDraft, Imported, NewCalendar, PreviewRepeat, ReadText, RepeatPreview, SpecialDay,
};
use jiff::{civil::Date, tz::TimeZone};
use uuid::Uuid;

use series::{Edit, Series};
use store::{Change, Row, Store};

#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    #[error("there is no such calendar or event")]
    NotFound,
    #[error("somebody else changed this in the meantime")]
    Conflict,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Date(#[from] DateError),
    #[error("the view of this live calendar has unexpected columns: {0}")]
    LiveView(serde_json::Error),
    #[error(transparent)]
    Home(#[from] HomeError),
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
}

/// The two databases one person can see.
struct Stores {
    family: Store,
    private: Store,
}

impl Stores {
    fn of(&self, audience: Audience) -> &Store {
        match audience {
            Audience::Family => &self.family,
            Audience::OnlyMe => &self.private,
        }
    }

    async fn calendars(&self) -> Result<Vec<Calendar>> {
        let mut all = self.family.calendars().await?;
        all.extend(self.private.calendars().await?);
        Ok(all)
    }

    async fn calendar(&self, id: Uuid) -> Result<Calendar> {
        match self.family.calendar(id).await? {
            Some(found) => Ok(found),
            None => self.private.calendar(id).await?.ok_or(CalendarError::NotFound),
        }
    }

    /// A calendar that people can put events into.
    async fn writable(&self, id: Uuid) -> Result<Calendar> {
        let calendar = self.calendar(id).await?;
        match calendar.details.content {
            CalendarContent::Events => Ok(calendar),
            _ => invalid("This calendar fills itself. Choose another one for the event"),
        }
    }

    async fn event(&self, id: Uuid) -> Result<(&Store, Row)> {
        if let Some(row) = self.family.event(id).await? {
            return Ok((&self.family, row));
        }
        let row = self.private.event(id).await?.ok_or(CalendarError::NotFound)?;
        Ok((&self.private, row))
    }
}

/// Puts the tables of the calendar into a database. Whoever opens a database does this before the AI can use it.
pub async fn furnish(home: Home, audience: Audience) -> Result<()> {
    Store::open(home, audience).await.map(drop)
}

impl Calendars {
    pub fn new(family: Home, private: PrivateHomes) -> Self {
        Self { family, private }
    }

    async fn stores(&self, viewer: Viewer) -> Result<Stores> {
        let private = self.private.open(viewer.user).await?.home;
        Ok(Stores {
            family: Store::open(self.family.clone(), Audience::Family).await?,
            private: Store::open(private, Audience::OnlyMe).await?,
        })
    }

    pub async fn calendars(&self, viewer: Viewer) -> Result<Vec<Calendar>> {
        self.stores(viewer).await?.calendars().await
    }

    pub async fn add_calendar(&self, viewer: Viewer, new: NewCalendar) -> Result<Calendar> {
        let stores = self.stores(viewer).await?;
        let details = check_calendar(new.details)?;
        stores.of(new.audience).add_calendar(details).await
    }

    pub async fn change_calendar(&self, viewer: Viewer, id: Uuid, edit: EditCalendar) -> Result<Calendar> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.calendar(id).await?;
        let details = check_calendar(edit.details)?;
        // Its events would still be there, but nobody could see them any more.
        let is_events = |content: &CalendarContent| matches!(content, CalendarContent::Events);
        if is_events(&calendar.details.content) != is_events(&details.content) {
            return invalid("A calendar with events cannot become one that fills itself, or the other way around");
        }
        stores.of(calendar.audience).change_calendar(id, edit.version, details).await
    }

    pub async fn delete_calendar(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.calendar(id).await?;
        stores.of(calendar.audience).delete_calendar(id).await
    }

    /// Everything to show between two days.
    pub async fn agenda(&self, viewer: Viewer, request: &AgendaRequest) -> Result<Agenda> {
        agenda::agenda(&self.stores(viewer).await?, request).await
    }

    pub async fn event(&self, viewer: Viewer, id: Uuid) -> Result<Event> {
        Ok(self.stores(viewer).await?.event(id).await?.1.event())
    }

    pub async fn search(&self, viewer: Viewer, text: &str) -> Result<Vec<Event>> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(vec![]);
        }
        let stores = self.stores(viewer).await?;
        let mut found = stores.family.search(text).await?;
        found.extend(stores.private.search(text).await?);
        found.sort_by_key(|row| std::cmp::Reverse(row.starts));
        Ok(found.iter().map(Row::event).collect())
    }

    /// `zone` is where the person is, which decides the day of a full moon.
    pub async fn add_event(&self, viewer: Viewer, details: EventDetails, zone: &TimeZone) -> Result<Event> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.writable(details.calendar).await?;
        let mut row = Row::new(check_event(details)?, Some(viewer.person));
        if let Some(repeat) = &row.repeat {
            let (when, repeat) = hub_dates::tidy_rule(&row.when(), repeat, zone)?;
            row.set_when(when);
            row.repeat = Some(repeat);
        }
        let (id, store) = (row.id, stores.of(calendar.audience));
        self.save(store, vec![Change::Add(row)]).await?;
        store.event(id).await?.map(|row| row.event()).ok_or(CalendarError::NotFound)
    }

    pub async fn change_event(&self, viewer: Viewer, id: Uuid, edit: EditEvent, zone: &TimeZone) -> Result<Event> {
        let stores = self.stores(viewer).await?;
        let (source, opened) = stores.event(id).await?;
        if opened.version != edit.version {
            return Err(CalendarError::Conflict);
        }
        let details = check_event(edit.details)?;
        let calendar = stores.writable(details.calendar).await?;
        let (series, original) = series_of(source, opened, edit.original).await?;
        let before = Series { event: series.event.clone(), exceptions: series.exceptions.clone() };
        let edit = Edit { scope: edit.scope, original, details };
        let (shown, changes) = series.edit(edit, zone)?;

        let target = stores.of(calendar.audience);
        if target.audience == source.audience {
            self.save(target, changes).await?;
        } else {
            let (arrive, leave) = move_between(before, changes, calendar.id);
            // First where it goes, then where it was: an interruption leaves it twice, but never loses it.
            self.save(target, arrive).await?;
            self.save(source, leave).await?;
        }
        target.event(shown).await?.map(|row| row.event()).ok_or(CalendarError::NotFound)
    }

    pub async fn delete_event(&self, viewer: Viewer, id: Uuid, delete: DeleteEvent, zone: &TimeZone) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let (store, opened) = stores.event(id).await?;
        let (series, original) = series_of(store, opened, delete.original).await?;
        self.save(store, series.delete(delete.scope, original, zone)?).await
    }

    async fn save(&self, store: &Store, changes: Vec<Change>) -> Result<()> {
        let people: Vec<Uuid> = changes
            .iter()
            .filter_map(|change| match change {
                Change::Add(row) | Change::Update(row) => Some(row.people.iter().map(|person| person.person)),
                Change::Delete(_) => None,
            })
            .flatten()
            .collect();
        store.know_people(&self.family, &people).await?;
        store.apply(changes).await
    }

    /// Reads an event written in plain English. Nothing is saved.
    pub async fn read(&self, viewer: Viewer, typed: &ReadText) -> Result<EventDraft> {
        let stores = self.stores(viewer).await?;
        let people: Vec<KnownPerson> = stores.family.known_people().await?;
        let mut draft = hub_dates::read::read_event(typed, &people)?;
        let mut before = stores.family.latest().await?;
        before.extend(stores.private.latest().await?);
        draft.calendar = suggest::calendar(&draft.title, &draft.people, &before);
        Ok(draft)
    }

    /// Gives a person a birthday, which then shows up in the live calendar for birthdays, or takes it away.
    pub async fn set_birthday(&self, viewer: Viewer, person: Uuid, birthday: Option<Date>) -> Result<()> {
        self.stores(viewer).await?.family.set_birthday(person, birthday).await
    }

    pub async fn import(&self, viewer: Viewer, calendar: Uuid, file: &str, zone: &str) -> Result<Imported> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.writable(calendar).await?;
        let store = stores.of(calendar.audience);
        let ics::File { rows, skipped } = ics::read(file, calendar.id, viewer.person, zone)?;
        let events = rows.len();

        // Importing a file again brings its events up to date instead of adding them twice.
        let known = store.imported(calendar.id).await?;
        let again = known.into_iter().filter(|(uid, _)| rows.iter().any(|row| row.uid.as_ref() == Some(uid)));
        let mut changes: Vec<Change> = again.map(|(_, id)| Change::Delete(id)).collect();
        changes.extend(rows.into_iter().map(Change::Add));
        store.apply(changes).await?;
        Ok(Imported { events, skipped })
    }

    /// The calendar as a file that other calendar programs understand.
    pub async fn export(&self, viewer: Viewer, calendar: Uuid, zone: &TimeZone) -> Result<String> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.writable(calendar).await?;
        let rows = stores.of(calendar.audience).events_of(calendar.id).await?;
        ics::write(&calendar.details.name, &rows, zone)
    }

    /// All events in one file, for programs that follow a calendar by its address. With `private`, also the ones that
    /// only this person can see.
    pub async fn feed(&self, viewer: Viewer, private: bool, zone: &TimeZone) -> Result<String> {
        let stores = self.stores(viewer).await?;
        let mut rows = vec![];
        for store in std::iter::once(&stores.family).chain(private.then_some(&stores.private)) {
            for calendar in store.calendars().await? {
                rows.extend(store.events_of(calendar.id).await?);
            }
        }
        ics::write("Home", &rows, zone)
    }
}

/// The days of the catalogue with the next times they happen.
pub fn special_days(from: Date, zone: &TimeZone) -> Vec<SpecialDay> {
    catalogue::all().iter().map(|day| day.info(from, zone)).collect()
}

/// What a repeat would do, in words and in dates.
pub fn preview(preview: &PreviewRepeat, zone: &TimeZone) -> Result<RepeatPreview> {
    let (when, repeat) = hub_dates::tidy_rule(&preview.when, &preview.repeat, zone)?;
    let next = hub_dates::next(&when, &repeat, 6, zone)?;
    Ok(RepeatPreview {
        description: hub_dates::describe(&when, &repeat),
        next: next.into_iter().map(|happening| happening.when).collect(),
    })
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

/// Divides changes over two databases, for an event that moves from the calendar of the family to a private one or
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

fn check_color(color: &str) -> Result<()> {
    let digits = color.strip_prefix('#').unwrap_or_default();
    if digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        invalid("A color looks like #3F7AE0")
    }
}

fn check_calendar(details: CalendarDetails) -> Result<CalendarDetails> {
    check_color(&details.color)?;
    match &details.content {
        CalendarContent::Holidays { country, region } if !holidays::exists(country, region.as_deref()) => {
            return invalid("The holidays of this country or region are not known");
        }
        CalendarContent::SpecialDays { days } => {
            if let Some(unknown) = days.iter().find(|id| catalogue::get(id).is_none()) {
                return invalid(format!("There is no special day called {unknown}"));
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
    Ok(CalendarDetails { name, ..details })
}

fn check_event(details: EventDetails) -> Result<EventDetails> {
    const LONG: usize = 50_000;
    if let Some(color) = &details.color {
        check_color(color)?;
    }
    if details.title.chars().count() > 500 {
        return invalid("The title is too long. The rest fits in the notes");
    }
    if details.notes.len() > LONG || details.location.len() > LONG {
        return invalid("The notes or the place are too long");
    }
    if details.reminders.len() > 20 || details.people.len() > 500 || details.about.len() > 500 {
        return invalid("That is too much for one event");
    }
    hub_dates::check_when(&details.when)?;
    if let Some(repeat) = &details.repeat {
        hub_dates::check_repeat(&details.when, repeat)?;
    }
    Ok(EventDetails { title: details.title.trim().into(), ..details })
}
