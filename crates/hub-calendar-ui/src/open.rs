//! Opens an event from anywhere in the app, next to where somebody clicked.

use std::sync::Arc;

use gpui_kit::{App, Window};
use hub_app::{Account, online};
use hub_client::{Error, Session, protocol::calendar::*};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{
    details::Details,
    page::{self, Known},
    words,
};

/// How many days ahead somebody most likely means the next one.
const SOON: i32 = 60;

/// Opens one occurrence of an event, or something else that is on a calendar.
pub fn open_event(occurrence: Occurrence, window: &mut Window, cx: &mut App) {
    open_found(|_| async move { Ok(Some(occurrence)) }, window, cx);
}

/// The same for a notification, which is in no window. Without any window the calendar opens, too.
pub fn open_event_from_afar(occurrence: Occurrence, cx: &mut App) {
    let window = cx.active_window().or_else(|| cx.windows().into_iter().next());
    let opened = window.map(|window| {
        window.update(cx, |_, window, cx| {
            window.activate_window();
            open_event(occurrence.clone(), window, cx);
        })
    });
    if !matches!(opened, Some(Ok(()))) {
        page::show(occurrence, cx);
    }
}

/// The next one of an event, or else the one on the day it is about.
pub fn open_event_on(event: Uuid, day: Date, window: &mut Window, cx: &mut App) {
    open_first(event, [(ZonedDateTime::now().date(), SOON), (day, 1)], window, cx);
}

/// The one on this day, or else the next one, for somebody who was told of it but took a while.
pub fn open_event_of(event: Uuid, day: Date, window: &mut Window, cx: &mut App) {
    open_first(event, [(day, 1), (ZonedDateTime::now().date(), SOON)], window, cx);
}

/// Looks in these days, from the first one and so many on.
fn open_first(event: Uuid, places: [(Date, i32); 2], window: &mut Window, cx: &mut App) {
    let find = move |session: Session| async move {
        for (from, days) in places {
            if let Some(found) = find_first(&session, event, from, days).await? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    };
    open_found(find, window, cx);
}

/// The first time an event happens within so many days.
pub(crate) async fn find_first(
    session: &Session,
    event: Uuid,
    from: Date,
    days: i32,
) -> Result<Option<Occurrence>, Error> {
    let to = words::days_after(from, days);
    let request = AgendaRequest { from, to, time_zone: hub_client::time_zone(), calendars: vec![] };
    let mut found = session.agenda(&request).await?.occurrences.into_iter();
    Ok(found.find(|occurrence| occurrence.event == Some(event)))
}

fn open_found<F>(find: impl FnOnce(Session) -> F + Send + 'static, window: &mut Window, cx: &mut App)
where
    F: Future<Output = Result<Option<Occurrence>, Error>> + Send + 'static,
{
    let session = Account::session(cx);
    let call = online(cx, async move {
        let found = find(session.clone());
        tokio::try_join!(found, session.calendars(), session.people())
    });
    window
        .spawn(cx, async move |cx| {
            let Ok((Some(occurrence), calendars, people)) = call.await else { return };
            let now = ZonedDateTime::now();
            let known = Known {
                calendars: Arc::new(calendars),
                people: Arc::new(people.into_iter().map(|person| person.person).collect()),
                today: now.date(),
                zone: now.time_zone().clone(),
            };
            let _ = cx.update(|window, cx| Details::open_from_elsewhere(occurrence, known, window, cx));
        })
        .detach();
}
