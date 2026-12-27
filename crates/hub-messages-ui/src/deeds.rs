//! What can be done with a chat. It is the same from the button over it and with a right click in the list.

use gpui_kit::{App, Window};
use hub_app::{Circles, HomeAssistant, edit_group, group_deeds, leave_group};
use hub_client::{
    messenger::{ChatKind, ChatView, Content, Wish},
    protocol::Circle,
};
use hub_ui::{Icon, Picked, Sure, region};
use hub_views::chat::{self, Deed, LEAVE, MUTE, Quiet, has_own_title, muted_until};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    chats::Chats,
    details::Details,
    page::open_apart,
    start::{AddPeople, Describe},
};

#[derive(Clone, Copy)]
enum Choice {
    Chat(Deed),
    Apart,
    /// What to do with the group at home whose chat it is, by its place in [`group_deeds`].
    Group(usize),
}

/// `is_apart` is for a chat that has its own window already.
pub fn deeds(
    chat: &ChatView,
    is_apart: bool,
    cx: &App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + use<>) {
    let of_group = group_of(chat, cx).map(|group| group_deeds(&group, false));
    let options = of_group.iter().flat_map(|(options, _)| options).cloned().enumerate();
    // Opening and editing it. Leaving and deleting come last.
    let (mut first, mut last): (Vec<_>, Vec<_>) = options
        .map(|(index, option)| (option, Choice::Group(index)))
        .partition(|(_, choice)| matches!(choice, Choice::Group(..2)));
    let mut apart = (!is_apart).then(|| {
        let option = Picked::from("Open in new window").icon(Icon::Apart).divided();
        (option, Choice::Apart)
    });
    let mut all = Vec::new();
    for deed in chat::deeds(chat, of_group.is_some(), Timestamp::now()) {
        let mut option = picked(deed, chat, cx);
        match deed {
            // What is about how somebody wants to have it comes after what is about the chat.
            Deed::Pin(_) => match apart.take() {
                Some(apart) => all.push(apart),
                None => option = option.divided(),
            },
            Deed::Leave => all.append(&mut last),
            _ => {}
        }
        all.push((option, Choice::Chat(deed)));
        all.append(&mut first);
    }
    all.extend(apart);
    all.append(&mut last);
    let (options, choices): (Vec<_>, Vec<_>) = all.into_iter().unzip();
    let (id, wanted) = (chat.id, chat.options);
    let run = move |index: usize, window: &mut Window, cx: &mut App| match choices.get(index) {
        Some(Choice::Chat(deed)) => match *deed {
            Deed::Details | Deed::Assistants => Details::show(id, window, cx),
            Deed::Describe => describe(id, window, cx),
            Deed::AddPeople => AddPeople::ask(id, window, cx),
            Deed::WithAi(home, on) => Chats::of(cx).read(cx).change(id, Wish::Ai { home, on }),
            Deed::Leave => leave(id, window, cx),
            Deed::Pin(_) | Deed::Unmute | Deed::Mute(_) => {
                if let Some(options) = deed.with(wanted, Timestamp::now()) {
                    Chats::of(cx).read(cx).set_options(id, options);
                }
            }
        },
        Some(Choice::Apart) => open_apart(id, cx),
        Some(Choice::Group(index)) => {
            if let Some((_, run)) = &of_group {
                run(*index, window, cx);
            }
        }
        None => {}
    };
    (options, run)
}

fn picked(deed: Deed, chat: &ChatView, cx: &App) -> Picked {
    let option = Picked::from(deed.name(chat, &HomeAssistant::called(cx)));
    match deed {
        Deed::Details if chat.kind == ChatKind::Direct => option.icon(Icon::Person),
        Deed::Details => option.icon(Icon::People),
        Deed::AddPeople => option.icon(Icon::PersonAdd),
        Deed::Describe => option.icon(Icon::Edit),
        Deed::WithAi(..) | Deed::Assistants => option.icon(Icon::Assistant),
        Deed::Pin(_) => option.icon(Icon::Named("pin")),
        Deed::Unmute => {
            let option = option.icon(Icon::Bell);
            match muted_until(&chat.options, &ZonedDateTime::now(), region()) {
                Some(until) => option.note(until),
                None => option,
            }
        }
        Deed::Mute(quiet) => {
            let option = option.icon(Icon::Named("bell-off"));
            if quiet == Quiet::ALL[0] { option.heading(MUTE) } else { option }
        }
        Deed::Leave => option.icon(Icon::SignOut).divided(),
    }
}

/// The group at home whose chat it is.
pub fn group_of(chat: &ChatView, cx: &App) -> Option<Circle> {
    Circles::get(chat.group.as_ref()?.id, cx).filter(|_| !chat.gone).cloned()
}

/// Asks what a group is called and what stands for it.
pub fn describe(chat: Uuid, window: &mut Window, cx: &mut App) {
    let chats = Chats::of(cx);
    let Some(chat) = chats.read(cx).view().chat(chat).cloned() else { return };
    if let Some(group) = group_of(&chat, cx) {
        return edit_group(group, window, cx);
    }
    let title = if has_own_title(&chat) { chat.title.clone() } else { String::new() };
    Describe::ask(chat, title, window, cx);
}

pub fn leave(chat: Uuid, window: &mut Window, cx: &mut App) {
    let group = Chats::of(cx).read(cx).view().chat(chat).and_then(|chat| group_of(chat, cx));
    if let Some(group) = group {
        return leave_group(&group, window, cx);
    }
    let leave = move |cx: &mut App| Chats::of(cx).read(cx).say(chat, Content::Leave);
    Sure::lose("Leave this chat?", LEAVE, "Leave", leave, window, cx);
}
