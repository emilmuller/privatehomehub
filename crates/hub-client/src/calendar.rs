use std::sync::Arc;

use hub_protocol::{AskedBy, Audience, WallPhoto, calendar::*, changes::DeletedBy, colors};
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Error, Session, copies::Copies, hub::read, now, phone::reader, time_zone};

mod ahead;
mod guests;

pub use ahead::Birthday;

/// The name of the copy of what is on.
const COPIED: &str = "agenda";

#[derive(Serialize, Deserialize)]
struct CopiedAgenda {
    request: AgendaRequest,
    agenda: Agenda,
}

impl CopiedAgenda {
    /// `None` if the copy does not have everything of this. Only the hub knows what is in a calendar that combines others.
    fn part(self, asked: &AgendaRequest) -> Option<Agenda> {
        let is_complete = self.request.from <= asked.from && asked.to <= self.request.to && asked.calendars.is_empty();
        let mut agenda = is_complete.then_some(self.agenda)?;
        let zone = TimeZone::get(&asked.time_zone).ok()?;
        let start = |day: Date| Some(day.to_zoned_datetime(zone.clone()).ok()?.timestamp());
        let (from, to) = (start(asked.from)?, start(asked.to)?);
        // Whole days begin when they do where somebody is now, which can be elsewhere than when this was kept.
        for one in &mut agenda.occurrences {
            if let When::Days { first, last } = one.when {
                (one.starts_at, one.ends_at) = (start(first)?, start(last.tomorrow().ok()?)?);
            }
        }
        // What takes no time is there at the moment it starts.
        agenda.occurrences.retain(|one| one.starts_at < to && (one.ends_at > from || one.starts_at >= from));
        Some(agenda)
    }
}

/// Everything here that depends on where you are uses the time zone of this device.
impl Session {
    pub async fn calendars(&self) -> Result<Vec<Calendar>, Error> {
        self.get("/calendars").await
    }

    pub async fn add_calendar(&self, calendar: &NewCalendar) -> Result<Calendar, Error> {
        self.post("/calendars", calendar).await
    }

    /// Fails with [`ProblemCode::Conflict`](hub_protocol::ProblemCode::Conflict) if somebody else was faster.
    pub async fn change_calendar(&self, id: Uuid, edit: &EditCalendar) -> Result<Calendar, Error> {
        self.put(&format!("/calendars/{id}"), edit).await
    }

    /// The calendar where these people have their events. If they have none yet, they get one with this name.
    pub async fn calendar_for(&self, audience: Audience, name: String) -> Result<Uuid, Error> {
        let all = self.calendars().await?;
        let is_theirs = |calendar: &&Calendar| calendar.audience == audience && calendar.details.content.can_change();
        if let Some(calendar) = all.iter().find(is_theirs) {
            return Ok(calendar.id);
        }
        let details = CalendarDetails {
            name,
            description: String::new(),
            color: colors::free(all.iter().map(|calendar| calendar.details.color.as_str())).into(),
            icon: None,
            people: Vec::new(),
            content: CalendarContent::Events,
        };
        Ok(self.add_calendar(&NewCalendar { audience, details }).await?.id)
    }

    /// Shows a calendar to the family, or keeps it to this person again.
    pub async fn share_calendar(&self, id: Uuid, audience: Audience) -> Result<Calendar, Error> {
        self.post(&format!("/calendars/{id}/share"), &ShareCalendar { audience }).await
    }

    /// Finds out what somebody typed or pasted to add a calendar that is elsewhere.
    pub async fn find_calendar(&self, text: &str) -> Result<FoundCalendar, Error> {
        self.post(&here("/calendar/find"), &FindCalendar { text: text.into() }).await
    }

    /// What is in an account right now. The hub asks the service.
    pub async fn calendars_in(&self, account: Uuid) -> Result<AccountCalendars, Error> {
        self.get(&format!("/calendar/accounts/{account}/calendars")).await
    }

    /// Connects some calendars of an account. Their events arrive a moment later.
    pub async fn connect_calendars(&self, account: Uuid, wanted: &ConnectCalendars) -> Result<Vec<Calendar>, Error> {
        self.post(&format!("/calendar/accounts/{account}/calendars"), wanted).await
    }

    /// Deletes a calendar with everything in it. Undoing the change that comes back restores it, unless it was connected
    /// to an account or belongs to another home. Then somebody has to connect or add it again.
    pub async fn delete_calendar(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/calendars/{id}"), |request| request).await?).await
    }

    pub async fn agenda(&self, request: &AgendaRequest) -> Result<Agenda, Error> {
        let copy = |copies: Arc<Copies>| {
            let request = request.clone();
            move || copies.remembered::<CopiedAgenda>(COPIED)?.part(&request)
        };
        let asked = AskedBy { asked: request.clone(), reader: reader() };
        self.unless_silent(self.ask("/calendar/agenda", &asked), copy).await
    }

    /// Keeps what is on from last month until a year from now on this device, so that people can look at any part of it
    /// while the hub cannot be reached. Only for a session [with copies](Self::with_copies).
    pub async fn copy_agenda(&self) -> Result<(), Error> {
        let month = now().date().first_of_month();
        let request = AgendaRequest {
            from: month.saturating_sub(1.month()),
            to: month.saturating_add(13.months()),
            time_zone: time_zone(),
            calendars: Vec::new(),
        };
        let asked = AskedBy { asked: request.clone(), reader: reader() };
        let agenda = self.post("/calendar/agenda", &asked).await?;
        self.copy(COPIED, CopiedAgenda { request, agenda });
        Ok(())
    }

    /// All photos that these calendars have of a day, in the order they were taken.
    pub async fn photos_on(&self, day: Date, calendars: Vec<Uuid>) -> Result<Vec<WallPhoto>, Error> {
        let request = AgendaRequest { from: day, to: day.saturating_add(1.day()), time_zone: time_zone(), calendars };
        let mut photos: Vec<WallPhoto> = Vec::new();
        for occurrence in self.agenda(&request).await?.occurrences {
            if let Look::Photos { photos: found, .. } = occurrence.look {
                photos.extend(found);
            }
        }
        photos.sort_by_key(|photo| (photo.taken_at, photo.id));
        photos.dedup_by_key(|photo| photo.id);
        Ok(photos)
    }

    pub async fn event(&self, id: Uuid) -> Result<Event, Error> {
        self.get(&format!("/calendar/events/{id}")).await
    }

    pub async fn search_events(&self, text: &str) -> Result<Vec<Event>, Error> {
        read(self.send(Method::GET, "/calendar/search", |request| request.query(&[("text", text)])).await?).await
    }

    pub async fn add_event(&self, event: &EventDetails) -> Result<Event, Error> {
        self.post(&here("/calendar/events"), event).await
    }

    /// The same with something that is attached to it from the start.
    pub async fn add_event_with(&self, event: &NewEvent) -> Result<Event, Error> {
        self.post(&here("/calendar/events"), event).await
    }

    /// Fails with [`ProblemCode::Conflict`](hub_protocol::ProblemCode::Conflict) if somebody else was faster.
    pub async fn change_event(&self, id: Uuid, edit: &EditEvent) -> Result<Event, Error> {
        self.put(&here(&format!("/calendar/events/{id}")), edit).await
    }

    pub async fn delete_event(&self, id: Uuid, delete: &DeleteEvent) -> Result<(), Error> {
        let path = here(&format!("/calendar/events/{id}/delete"));
        self.send(Method::POST, &path, |request| request.json(delete)).await.map(drop)
    }

    /// Somebody at home knows whether a guest comes.
    pub async fn say_guest_reply(&self, event: Uuid, contact: Uuid, reply: Reply) -> Result<Guest, Error> {
        let path = format!("/calendar/events/{event}/guests/{contact}/reply");
        Ok(self.send(Method::PUT, &path, |request| request.json(&reply)).await?.json().await?)
    }

    /// Takes back a change that was given this name, see [`EditEvent::undo`].
    pub async fn undo_event_change(&self, undo: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/calendar/undo/{undo}"), |request| request).await.map(drop)
    }

    /// Understands an event in plain English without saving it.
    pub async fn read_event(&self, typed: &ReadText) -> Result<EventDraft, Error> {
        self.post("/calendar/read", typed).await
    }

    /// The catalogue of feasts, moon phases and other days that move around.
    pub async fn special_days(&self) -> Result<Vec<SpecialDay>, Error> {
        self.get(&here("/calendar/special-days")).await
    }

    /// The parts of the hub that can fill a calendar, such as the weather.
    pub async fn calendar_providers(&self) -> Result<Vec<ProviderAbout>, Error> {
        self.get(&here("/calendar/providers")).await
    }

    /// Ticks off or moves something that another part of the hub put into this calendar.
    pub async fn touch_provided(&self, calendar: Uuid, touch: &TouchProvided) -> Result<(), Error> {
        let path = format!("/calendars/{calendar}/touch");
        self.send(Method::POST, &path, |request| request.json(touch)).await.map(drop)
    }

    /// The countries whose public holidays the hub knows.
    pub async fn holiday_countries(&self) -> Result<Vec<Country>, Error> {
        self.get("/calendar/countries").await
    }

    pub async fn set_birthday(&self, person: Uuid, birthday: Option<Date>) -> Result<(), Error> {
        let path = format!("/people/{person}/birthday");
        self.send(Method::PUT, &path, |request| request.json(&birthday)).await.map(drop)
    }

    /// Gives an iCalendar file a private calendar of its own, or updates the one it got the last time.
    pub async fn bring_calendar(&self, name: &str, file: &str) -> Result<Imported, Error> {
        let query = [("name", name), ("time_zone", &time_zone())];
        let send = |request: reqwest::RequestBuilder| request.query(&query).body(file.to_owned());
        read(self.send(Method::POST, "/calendar/bring", send).await?).await
    }

    /// What is in an iCalendar file, before anybody adds it.
    pub async fn look_into_events(&self, file: &str) -> Result<CalendarFile, Error> {
        let path = here("/calendar/look");
        read(self.send(Method::POST, &path, |request| request.body(file.to_owned())).await?).await
    }

    /// Adds the events of an iCalendar file. Doing it again with a newer version of the file updates those that nobody
    /// changed here.
    pub async fn import_events(&self, calendar: Uuid, file: &str) -> Result<Imported, Error> {
        let path = here(&format!("/calendars/{calendar}/import"));
        read(self.send(Method::POST, &path, |request| request.body(file.to_owned())).await?).await
    }

    /// A calendar as an iCalendar file.
    pub async fn export_events(&self, calendar: Uuid) -> Result<String, Error> {
        let path = here(&format!("/calendars/{calendar}/export"));
        Ok(self.send(Method::GET, &path, |request| request).await?.text().await?)
    }
}

pub(crate) fn here(path: &str) -> String {
    // Names of time zones only have letters, digits and `/_+-`. Of those, a `+` would become a space.
    format!("{path}?time_zone={}", time_zone().replace('+', "%2B"))
}
