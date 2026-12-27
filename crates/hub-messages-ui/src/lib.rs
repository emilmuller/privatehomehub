//! The screens for chats between people.
//!
//! - `chats` keeps up with the hub, wherever in the app people are.
//! - `conversation` draws one chat, `composer` where people write. `hub_views::chat` turns it into the lines people see.
//! - `assistants` is about those of the homes in a chat: who they are, and who wants them there.
//! - `page` puts everything together, with `details` on the right and `start` for new chats.
//! - `how_long` asks for how long to share where somebody is, and `whereabouts` is everybody who does. `hub-atlas-ui`
//!   puts them on the map.
//! - `group` is the dialog about a group, and what the rest of the app gets to know about its chat.
//! - `person` is what the window of a person shows of it.
//! - `poll` asks everybody in a chat to choose something.
//! - `places` is where everybody is, apart from the chats because it changes all the time.
//! - `old` shows chats from other apps, to look back at. `sent` is what both kinds of chats do with files, and `album` the
//!   window with their pictures.

mod album;
mod assistants;
#[cfg_attr(target_family = "wasm", path = "calls_in_browser.rs")]
mod calls;
mod chats;
mod composer;
mod conversation;
mod deeds;
mod details;
mod emblem;
mod faces;
mod group;
mod group_photos;
mod how_long;
mod old;
mod page;
mod person;
mod photo;
mod pictures;
mod places;
mod poll;
mod sent;
mod share_where;
mod start;
mod voices;
mod whereabouts;

pub use group::{GroupTalk, message_group};
pub use page::{begin_message, can_write_to, friends, show_message, write_to};
pub use person::{ShareWith, WhereIs};
pub use places::{InShort, Steady, where_people_are};
pub use share_where::ShareWhere;
pub use start::NewMeeting;
pub use whereabouts::{OnSharer, Sharers, SharingPill, Somebody, find_everywhere as find_people_on_map};

use std::sync::Arc;

use gpui_kit::App;
use hub_app::{Create, Section, Seen};
use hub_client::messenger::ChatView;
use hub_ui::Icon;
use uuid::Uuid;

/// Says something in a chat without opening it, as somebody does in a notification. The app may only be starting.
pub fn reply(chat: Uuid, words: String, cx: &mut App) {
    chats::Chats::of(cx).update(cx, |chats, _| chats.say_once_open(chat, words));
}

/// Every chat as this device knows it, for whoever makes a copy. `None` while something may still be missing.
pub fn all_chats(cx: &mut App) -> Option<Vec<Arc<ChatView>>> {
    let chats = chats::Chats::of(cx);
    let chats = chats.read(cx);
    (chats.is_open() && !chats.is_catching_up()).then(|| chats.view().chats.clone())
}

/// Stays open while people go to other places in the app, so that half a sentence is still there later.
pub const MESSAGES: Section =
    Section::new("messages", "Messages", Icon::Named("messages"), |window, cx| page::Messages::of(window, cx).into())
        .seen(Seen::Each)
        .about("Chats and calls")
        .also("whatsapp, signal, sms, texts, inbox, meldinger")
        .size(980., 720.)
        .comes_back()
        .things(page::thing)
        .opens(page::opens)
        .finds(page::find_everywhere)
        .takes(page::takers)
        .creates(
            Create::of("New chat", |window, cx| {
                page::Messages::of(window, cx).update(cx, |page, cx| page.start(None, window, cx));
            })
            .also("send message, write to someone, text someone, sms, talk to someone, send photo, send melding"),
        )
        .also_creates(&[
            Create::of("New meeting", |window, cx| start::NewMeeting::ask(window, cx))
                .also("video call, call someone, phone call, video chat, zoom, teams, facetime, ring, videosamtale"),
            Create::of("New group", |window, cx| {
                page::Messages::of(window, cx).update(cx, |page, cx| page.start_group(window, cx));
            })
            .also("group chat, family chat, chat with several people, message everyone, gruppe"),
            Create::of("New poll", |window, cx| poll::new_poll(window, cx))
                .also("vote, survey, ask everyone, let everyone choose, decide together, questionnaire, avstemning"),
        ])
        .starts(|cx| {
            cx.set_global(group::WAYS);
            chats::Chats::of(cx);
            whereabouts::say_while_shared(cx);
        });
