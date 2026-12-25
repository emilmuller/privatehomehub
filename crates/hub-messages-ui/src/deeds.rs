//! What can be done with a chat. It is the same from the button over it and with a right click in the list.

use gpui_kit::{App, Window};
use hub_app::HomeAssistant;
use hub_client::messenger::{ChatKind, ChatView, Content, Wish};
use hub_ui::{Icon, Picked, Sure};
use uuid::Uuid;

use crate::{
    chats::Chats,
    details::Details,
    faces::others,
    page::open_apart,
    rows::first_name,
    start::{AddPeople, Describe},
};

#[derive(Clone, Copy)]
enum Deed {
    Details,
    Describe,
    Add,
    WithAi(bool),
    Apart,
    Leave,
}

/// `is_apart` is for a chat that has its own window already.
pub fn deeds(
    chat: &ChatView,
    is_apart: bool,
    cx: &App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + use<>) {
    let is_group = chat.kind == ChatKind::Group;
    let mut all = vec![(about(chat), Deed::Details)];
    if !chat.gone {
        if is_group {
            all.push((Picked::from("Add people").icon(Icon::PersonAdd), Deed::Add));
            all.push((Picked::from("Edit name and picture").icon(Icon::Edit), Deed::Describe));
        }
        let has_ai = chat.has_ai();
        let words = format!("{} {}", if has_ai { "Remove" } else { "Add" }, HomeAssistant::called(cx));
        all.push((Picked::from(words).icon(Icon::Assistant), Deed::WithAi(!has_ai)));
    }
    if !is_apart {
        all.push((Picked::from("Open in new window").icon(Icon::Apart).divided(), Deed::Apart));
    }
    if is_group && !chat.gone {
        all.push((Picked::from("Leave chat").icon(Icon::SignOut).divided(), Deed::Leave));
    }
    let (options, deeds): (Vec<_>, Vec<_>) = all.into_iter().unzip();
    let id = chat.id;
    let run = move |index: usize, window: &mut Window, cx: &mut App| match deeds.get(index) {
        Some(Deed::Details) => Details::show(id, window, cx),
        Some(Deed::Describe) => describe(id, window, cx),
        Some(Deed::Add) => AddPeople::ask(id, window, cx),
        Some(Deed::WithAi(on)) => Chats::of(cx).read(cx).change(id, Wish::Ai(*on)),
        Some(Deed::Apart) => open_apart(id, cx),
        Some(Deed::Leave) => leave(id, window, cx),
        None => {}
    };
    (options, run)
}

/// What there is to see in the [`Details`].
fn about(chat: &ChatView) -> Picked {
    match chat.kind {
        ChatKind::Direct => Picked::from("Contact info").icon(Icon::Person),
        _ => Picked::from("Members").icon(Icon::People),
    }
}

/// Asks what a group is called and what stands for it.
pub fn describe(chat: Uuid, window: &mut Window, cx: &mut App) {
    let chats = Chats::of(cx);
    let Some(chat) = chats.read(cx).view().chat(chat).cloned() else { return };
    let title = if has_own_title(&chat) { chat.title.clone() } else { String::new() };
    Describe::ask(chat.id, title, chat.emoji.clone(), window, cx);
}

pub fn leave(chat: Uuid, window: &mut Window, cx: &mut App) {
    let leave = move |cx: &mut App| Chats::of(cx).read(cx).say(chat, Content::Leave);
    let words = "The others will see that you left. You can still read old messages, and someone in the chat has to \
                 add you to join again.";
    Sure::ask("Leave this chat?", words, "Leave", "Cancel", leave, window, cx);
}

/// Whether somebody named the group, instead of it being called after those in it.
fn has_own_title(chat: &ChatView) -> bool {
    let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
    chat.title != names.join(", ") && !names.is_empty()
}
