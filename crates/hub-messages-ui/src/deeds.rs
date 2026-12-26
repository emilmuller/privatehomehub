//! What can be done with a chat. It is the same from the button over it and with a right click in the list.

use gpui_kit::{App, Window};
use hub_app::{Circles, HomeAssistant, edit_group, group_deeds, leave_group};
use hub_client::{
    messenger::{ChatKind, ChatView, Content, Wish},
    protocol::{
        Circle, HubKey,
        chats::{ChatOptions, Mute},
    },
};
use hub_ui::{Icon, Picked, Sure, region};
use hub_views::chat::{first_name, others};
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    chats::Chats,
    details::Details,
    page::open_apart,
    start::{AddPeople, Describe},
};

#[derive(Clone, Copy)]
enum Deed {
    Details,
    Describe,
    Add,
    WithAi(HubKey, bool),
    Options(ChatOptions),
    Apart,
    Leave,
    /// What to do with the group at home whose chat it is, by its place in [`group_deeds`].
    Group(usize),
}

/// `is_apart` is for a chat that has its own window already.
pub fn deeds(
    chat: &ChatView,
    is_apart: bool,
    cx: &App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + use<>) {
    let group = group_of(chat, cx);
    // The people of the home whose group it is look after it.
    let is_group = chat.kind == ChatKind::Group && group.is_none() && chat.guest_of.is_none();
    let of_group = group.map(|group| group_deeds(&group, false));
    let mut all = vec![(about(chat), Deed::Details)];
    if let Some((options, _)) = &of_group {
        // Opening and editing it. Leaving and deleting come last.
        all.extend(options.iter().take(2).cloned().enumerate().map(|(index, option)| (option, Deed::Group(index))));
    }
    if !chat.gone {
        if is_group && chat.can_be_changed() {
            all.push((Picked::from("Add people").icon(Icon::PersonAdd), Deed::Add));
            all.push((Picked::from("Edit name and picture").icon(Icon::Edit), Deed::Describe));
        }
        match chat.homes.as_slice() {
            // Removing it is always possible.
            [_] if !chat.can_be_changed() && !chat.has_ai() => {}
            [home] => {
                let has_ai = chat.has_ai();
                let words = format!("{} {}", if has_ai { "Remove" } else { "Add" }, HomeAssistant::called(cx));
                all.push((Picked::from(words).icon(Icon::Assistant), Deed::WithAi(home.key, !has_ai)));
            }
            // Whose is a choice of its own.
            _ => all.push((Picked::from("Assistants").icon(Icon::Assistant), Deed::Details)),
        }
    }
    if !is_apart {
        all.push((Picked::from("Open in new window").icon(Icon::Apart).divided(), Deed::Apart));
    }
    if !chat.gone {
        all.extend(options_of(chat, is_apart));
    }
    if let Some((options, _)) = &of_group {
        all.extend(options.iter().cloned().enumerate().skip(2).map(|(index, option)| (option, Deed::Group(index))));
    }
    if (is_group || chat.guest_of.is_some()) && !chat.gone {
        all.push((Picked::from("Leave chat").icon(Icon::SignOut).divided(), Deed::Leave));
    }
    let (options, deeds): (Vec<_>, Vec<_>) = all.into_iter().unzip();
    let id = chat.id;
    let run = move |index: usize, window: &mut Window, cx: &mut App| match deeds.get(index) {
        Some(Deed::Details) => Details::show(id, window, cx),
        Some(Deed::Describe) => describe(id, window, cx),
        Some(Deed::Add) => AddPeople::ask(id, window, cx),
        Some(Deed::WithAi(home, on)) => Chats::of(cx).read(cx).change(id, Wish::Ai { home: *home, on: *on }),
        Some(Deed::Options(options)) => Chats::of(cx).read(cx).set_options(id, *options),
        Some(Deed::Apart) => open_apart(id, cx),
        Some(Deed::Leave) => leave(id, window, cx),
        Some(Deed::Group(index)) => {
            if let Some((_, run)) = &of_group {
                run(*index, window, cx);
            }
        }
        None => {}
    };
    (options, run)
}

/// Pinning and muting it.
fn options_of(chat: &ChatView, divided: bool) -> Vec<(Picked, Deed)> {
    let (now, options) = (Timestamp::now(), chat.options);
    let pin = Picked::from(if options.pinned { "Unpin" } else { "Pin to top" }).icon(Icon::Named("pin"));
    let pin = if divided { pin.divided() } else { pin };
    let mut all = vec![(pin, Deed::Options(ChatOptions { pinned: !options.pinned, ..options }))];
    let mute = |mute: Option<Mute>| Deed::Options(ChatOptions { mute, ..options });
    if options.is_muted(now) {
        let unmute = Picked::from("Unmute notifications").icon(Icon::Bell);
        let unmute = match options.mute {
            Some(Mute::Until(end)) => unmute.note(format!("Muted until {}", until(end, &ZonedDateTime::now()))),
            _ => unmute,
        };
        all.push((unmute, mute(None)));
        return all;
    }
    let off = || Icon::Named("bell-off");
    let hours = |hours: i64| mute(Some(Mute::Until(now + SignedDuration::from_hours(hours))));
    all.push((Picked::from("For 8 hours").icon(off()).heading("Mute notifications"), hours(8)));
    all.push((Picked::from("For 1 week").icon(off()), hours(7 * 24)));
    all.push((Picked::from("Always").icon(off()), mute(Some(Mute::Always))));
    all
}

/// Such as `18:30`, or `Friday at 18:30` on another day.
fn until(end: Timestamp, now: &ZonedDateTime) -> String {
    let end = now.time_zone().to_datetime(end);
    let time = region().time(end.time());
    if end.date() == now.date() { time } else { format!("{} at {time}", end.strftime("%A")) }
}

/// What there is to see in the [`Details`].
fn about(chat: &ChatView) -> Picked {
    match chat.kind {
        ChatKind::Direct => Picked::from("Contact info").icon(Icon::Person),
        _ => Picked::from("Members").icon(Icon::People),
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
    let words = "The others will see that you left. You can still read old messages, and someone in the chat has to \
                 add you to join again.";
    Sure::ask("Leave this chat?", words, "Leave", "Cancel", leave, window, cx);
}

/// Whether somebody named the group, instead of it being called after those in it.
fn has_own_title(chat: &ChatView) -> bool {
    let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
    chat.title != names.join(", ") && !names.is_empty()
}
