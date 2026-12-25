//! Who a chat is with, as a picture.

use std::collections::BTreeSet;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Pixels, div, linear_color_stop, linear_gradient, px};
use hub_app::HomeAssistant;
use hub_client::messenger::{ChatKind, ChatView, Emblem, MemberRole, MemberView, Reach};
use hub_ui::{ActiveStyle, Avatar, Faces, GROUP, StyledText, colors_of};
use uuid::Uuid;

/// Everybody but the one who looks and the AI.
pub fn others(chat: &ChatView) -> impl Iterator<Item = &MemberView> {
    chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai)
}

/// Whose home the hub cannot reach any more, if nobody else is left to talk to.
pub fn cut_off(chat: &ChatView) -> Option<&MemberView> {
    let mut others = others(chat).peekable();
    let first = *others.peek()?;
    others.all(|member| member.reach == Reach::Cut).then_some(first)
}

/// What to know about homes that do not answer, in a few words.
pub fn silence(chat: &ChatView) -> Option<String> {
    if let Some(home) = &chat.waits_for {
        return Some(format!("{home} is offline. Your messages will be sent when it's back online."));
    }
    let away = others(chat).filter(|member| member.reach == Reach::Away).filter_map(|member| member.home.as_deref());
    let away: Vec<&str> = away.collect::<BTreeSet<_>>().into_iter().collect();
    let homes = match away.as_slice() {
        [] => return None,
        [home] => (*home).to_owned(),
        [homes @ .., last] => format!("{} and {last}", homes.join(", ")),
    };
    Some(format!("{homes} {} offline. Messages will be delivered later.", if away.len() == 1 { "is" } else { "are" }))
}

/// The other person, or the photo or the emoji of a group, or a few of those in it.
pub fn face(chat: &ChatView, size: Pixels, cx: &App) -> AnyElement {
    if Faces::knows(chat.id, cx) {
        return Avatar::new(chat.title.clone()).of(chat.id).size(size).round(GROUP).into_any_element();
    }
    if let Emblem::Emoji(emoji) = &chat.emblem {
        return emblem(emoji, &chat.title, size);
    }
    if chat.kind == ChatKind::Direct {
        let person = others(chat).next().and_then(|other| other.person);
        return Avatar::new(chat.title.clone()).of(person).size(size).into_any_element();
    }
    several(&names_in(chat), &chat.title, size, cx)
}

/// Those in a chat who can stand for it.
pub fn names_in(chat: &ChatView) -> Vec<(String, Option<Uuid>)> {
    others(chat).map(|member| (member.name.clone(), member.person)).collect()
}

/// A few of the people in a group called `title`.
pub fn several(people: &[(String, Option<Uuid>)], title: &str, size: Pixels, cx: &App) -> AnyElement {
    match people {
        [] => emblem("💬", title, size),
        [(name, person)] => Avatar::new(name.clone()).of(*person).size(size).into_any_element(),
        [(first, first_person), (second, second_person), ..] => {
            let small = size * 0.66;
            let rim = cx.style().colors.window;
            div()
                .relative()
                .flex_none()
                .size(size)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .child(Avatar::new(second.clone()).of(*second_person).size(small)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(-1.))
                        .bottom(px(-1.))
                        .p(px(1.5))
                        .rounded_full()
                        .bg(rim)
                        .child(Avatar::new(first.clone()).of(*first_person).size(small)),
                )
                .into_any_element()
        }
    }
}

/// An emoji on a colour that belongs to the name.
pub fn emblem(emoji: &str, name: &str, size: Pixels) -> AnyElement {
    let (light, deep) = colors_of(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * GROUP)
        .bg(linear_gradient(
            145.,
            linear_color_stop(light.opacity(0.55), 0.),
            linear_color_stop(deep.opacity(0.55), 1.),
        ))
        .border_1()
        .border_color(light.opacity(0.4))
        .text_emoji()
        .text_size(size * 0.5)
        .line_height(size)
        .child(emoji.to_owned())
        .into_any_element()
}

/// The face of a member.
pub fn member_face(id: u64, member: &MemberView, size: Pixels, cx: &App) -> AnyElement {
    match member.role {
        MemberRole::Ai => ai_face(id, size, false, cx),
        _ => Avatar::new(member.name.clone()).of(member.person).size(size).into_any_element(),
    }
}

pub fn ai_face(id: u64, size: Pixels, is_working: bool, cx: &App) -> AnyElement {
    HomeAssistant::face(("ai-face", id), size, cx).working(is_working).into_any_element()
}
