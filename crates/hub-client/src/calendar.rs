use hub_protocol::calendar::*;
use jiff::{civil::Date, tz::TimeZone};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

/// Where this device is, such as `Europe/Copenhagen`.
pub fn time_zone() -> String {
    TimeZone::system().iana_name().unwrap_or("UTC").to_owned()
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

    /// Deletes a calendar with everything in it.
    pub async fn delete_calendar(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/calendars/{id}"), |request| request).await.map(drop)
    }

    pub async fn agenda(&self, request: &AgendaRequest) -> Result<Agenda, Error> {
        self.post("/calendar/agenda", request).await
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

    /// Fails with [`ProblemCode::Conflict`](hub_protocol::ProblemCode::Conflict) if somebody else was faster.
    pub async fn change_event(&self, id: Uuid, edit: &EditEvent) -> Result<Event, Error> {
        self.put(&here(&format!("/calendar/events/{id}")), edit).await
    }

    pub async fn delete_event(&self, id: Uuid, delete: &DeleteEvent) -> Result<(), Error> {
        let path = here(&format!("/calendar/events/{id}/delete"));
        self.send(Method::POST, &path, |request| request.json(delete)).await.map(drop)
    }

    /// Takes back a change that was given this name, see [`EditEvent::undo`].
    pub async fn undo_event_change(&self, undo: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/calendar/undo/{undo}"), |request| request).await.map(drop)
    }

    /// Understands an event in plain English without saving it.
    pub async fn read_event(&self, typed: &ReadText) -> Result<EventDraft, Error> {
        self.post("/calendar/read", typed).await
    }

    pub async fn preview_repeat(&self, repeat: &PreviewRepeat) -> Result<RepeatPreview, Error> {
        self.post(&here("/calendar/preview"), repeat).await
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

fn here(path: &str) -> String {
    // Names of time zones only have letters, digits and `/_+-`. Of those, a `+` would become a space.
    format!("{path}?time_zone={}", time_zone().replace('+', "%2B"))
}
