//! Opens whatever a notice or a sentence is about.

use gpui_kit::{App, Window};
use hub_app::{Account, go_to, go_to_screen, online, show, thing as thing_with};
use hub_calendar_ui::{open_event_of, show_day};
use hub_client::protocol::notices::{Thing, ThingKind};
use hub_mail_ui::show_thread;
use hub_weather_ui::WEATHER;
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

/// Shows it, next to where somebody clicked if it is small.
pub fn open(thing: &Thing, window: &mut Window, cx: &mut App) {
    let (id, day) = thing.id_and_day();
    let read = |day: &str| day.parse::<Date>().ok();
    let known = id.parse().ok();
    match (thing.kind, known) {
        (ThingKind::Event, Some(event)) => {
            let day = day.and_then(read).unwrap_or_else(|| ZonedDateTime::now().date());
            open_event_of(event, day, window, cx);
        }
        (ThingKind::Paper, Some(paper)) => open_paper(paper, window, cx),
        (ThingKind::Mail, Some(thread)) => show_thread(thread, cx),
        (ThingKind::Screen, Some(screen)) => go_to_screen(screen, cx),
        (ThingKind::Day, _) => {
            if let Some(day) = read(id) {
                show_day(day, cx);
            }
        }
        (ThingKind::Weather, _) => go_to(WEATHER.id, cx),
        (ThingKind::File, _) => show_key(&format!("photos:{id}"), cx),
        (ThingKind::Person, _) => show_key(&format!("people:{id}"), cx),
        (ThingKind::Chat, _) => show_key(&format!("{}:{id}", hub_chat_ui::ASSISTANT.id), cx),
        (ThingKind::Conversation, _) => show_key(&format!("{}:{id}", hub_messages_ui::MESSAGES.id), cx),
        _ => {}
    }
}

/// A letter has no page of its own. It is shown in the chat or the mail that it came with, or else as the original.
pub fn open_paper(paper: Uuid, window: &mut Window, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.paper(paper).await });
    window
        .spawn(cx, async move |cx| {
            let paper = match answer.await {
                Ok(paper) => paper,
                Err(error) => return tracing::warn!("A letter cannot be shown: {error}"),
            };
            let original = || Some(Thing::new(ThingKind::File, paper.originals.first()?.file));
            if let Some(place) = paper.place.clone().or_else(original) {
                let _ = cx.update(|window, cx| open(&place, window, cx));
            }
        })
        .detach();
}

fn show_key(key: &str, cx: &mut App) {
    if let Some(thing) = thing_with(key, cx) {
        show(thing, cx);
    }
}
