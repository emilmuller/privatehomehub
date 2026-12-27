//! Opens whatever a notice or a sentence is about.

use gpui_kit::{App, Window};
use hub_accounts_ui::sign_in_again;
use hub_app::{Account, go_to, go_to_part, go_to_screen, invite, online, show, thing as thing_with, window_used_last};
use hub_calendar_ui::{open_event_of, show_day};
use hub_client::protocol::notices::{Thing, ThingKind};
use hub_features_ui::{open_by_id, open_from_home};
use hub_files_ui::{BACKUPS, open_by_id as open_file};
use hub_mail_ui::{open_draft, show_place, show_thread};
use hub_messages_ui::show_message;
use hub_weather_ui::WEATHER;
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::locate::locate;

/// Shows it, next to where somebody clicked if it is small.
pub fn open(thing: &Thing, window: &mut Window, cx: &mut App) {
    let (id, day) = thing.id_and_part();
    match (thing.kind, id.parse()) {
        (ThingKind::Event, Ok(event)) => {
            let day = day.and_then(|day| day.parse().ok()).unwrap_or_else(|| ZonedDateTime::now().date());
            open_event_of(event, day, window, cx);
        }
        (ThingKind::FeatureRequest, Ok(request)) => open_by_id(request, window, cx),
        (ThingKind::HomeRequest, Ok(request)) => open_from_home(request, window, cx),
        (ThingKind::AddOn, Ok(add_on)) => hub_add_ons_ui::open(add_on, window, cx),
        (ThingKind::SetUp, _) if id == "location" => locate(window, cx),
        _ => open_window(thing, cx),
    }
}

/// The same for whoever is in no window, such as somebody who clicks a notification.
pub fn open_from_afar(thing: &Thing, cx: &mut App) {
    if !matches!(thing.kind, ThingKind::Event | ThingKind::SetUp) {
        return open_window(thing, cx);
    }
    let opened = window_used_last(cx).map(|window| {
        window.update(cx, |_, window, cx| {
            window.activate_window();
            open(thing, window, cx);
        })
    });
    if !matches!(opened, Some(Ok(()))) {
        if thing.kind == ThingKind::SetUp {
            return open_window(thing, cx);
        }
        let day = thing.id_and_part().1.and_then(|day| day.parse().ok());
        show_day(day.unwrap_or_else(|| ZonedDateTime::now().date()), cx);
    }
}

/// Shows what has a window of its own.
fn open_window(thing: &Thing, cx: &mut App) {
    let (id, part) = thing.id_and_part();
    match (thing.kind, id.parse().ok()) {
        (ThingKind::Paper, Some(paper)) => open_paper(paper, cx),
        (ThingKind::Mail, Some(thread)) => show_thread(thread, cx),
        (ThingKind::MailList, _) => {
            if let Ok(place) = serde_json::from_value(serde_json::json!({ "in": id })) {
                show_place(place, cx);
            }
        }
        (ThingKind::Draft, Some(draft)) => open_draft(draft, cx),
        (ThingKind::Screen, Some(screen)) => go_to_screen(screen, cx),
        (ThingKind::Day, _) => {
            if let Ok(day) = id.parse::<Date>() {
                show_day(day, cx);
            }
        }
        (ThingKind::Weather, _) => go_to(WEATHER.id, cx),
        (ThingKind::House, _) => go_to("house", cx),
        (ThingKind::Account, Some(account)) => sign_in_again(account, cx),
        (ThingKind::Backups, _) => go_to(BACKUPS.id, cx),
        (ThingKind::EmergencyAccess, _) => go_to("security", cx),
        (ThingKind::FeatureRequest | ThingKind::HomeRequest, _) => go_to_part("customize", "Feature requests", cx),
        (ThingKind::AddOn, _) => go_to_part("customize", hub_add_ons_ui::PLACE, cx),
        (ThingKind::SetUp, _) if id == "family" => invite(cx),
        (ThingKind::SetUp, _) if id == "password" => go_to("security", cx),
        (ThingKind::SetUp, _) => go_to("your-home", cx),
        (ThingKind::Contacts, _) => go_to_part("people", "Contacts", cx),
        (ThingKind::Wiki, _) if id.is_empty() => go_to("wiki", cx),
        (ThingKind::Wiki, _) => show_key(&format!("wiki:page/{id}"), cx),
        (ThingKind::File, Some(file)) => open_file(file, cx),
        (ThingKind::Person, _) => show_key(&format!("people:{id}"), cx),
        (ThingKind::Post, _) => show_key(&format!("posts:{id}"), cx),
        (ThingKind::Chat, _) => show_key(&format!("{}:{id}", hub_chat_ui::ASSISTANT.id), cx),
        (ThingKind::Conversation, Some(chat)) if part.is_some() => {
            show_message(chat, part.and_then(|message| message.parse().ok()), cx);
        }
        (ThingKind::Conversation, _) => show_key(&format!("{}:{id}", hub_messages_ui::MESSAGES.id), cx),
        _ => {}
    }
}

/// A letter has no page of its own. It is shown in the chat or the mail that it came with, or else as the original. The
/// window where somebody clicked may be gone by the time the hub has said where that is, as the search is.
pub fn open_paper(paper: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.paper(paper).await });
    cx.spawn(async move |cx| {
        let paper = match answer.await {
            Ok(paper) => paper,
            Err(error) => return tracing::warn!("A letter cannot be shown: {error}"),
        };
        let original = || Some(Thing::new(ThingKind::File, paper.originals.first()?.file));
        if let Some(place) = paper.place.clone().or_else(original) {
            cx.update(|cx| open_window(&place, cx));
        }
    })
    .detach();
}

fn show_key(key: &str, cx: &mut App) {
    if let Some(thing) = thing_with(key, cx) {
        show(thing, cx);
    }
}
