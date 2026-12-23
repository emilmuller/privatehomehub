//! Who a chat is with, as a picture.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Pixels, div, linear_color_stop, linear_gradient, px};
use hub_client::messenger::{ChatKind, ChatView, MemberRole, MemberView};
use hub_ui::{ActiveStyle, Avatar, Light, StyledText, colors_of};

/// Everybody but the one who looks and the AI.
pub fn others(chat: &ChatView) -> impl Iterator<Item = &MemberView> {
    chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai)
}

/// The other person, or the emoji of a group, or a few of those in it.
pub fn face(chat: &ChatView, size: Pixels, cx: &App) -> AnyElement {
    if !chat.emoji.is_empty() {
        return emblem(&chat.emoji, &chat.title, size);
    }
    let others: Vec<&MemberView> = others(chat).collect();
    match (chat.kind, others.as_slice()) {
        (_, [other]) => Avatar::new(chat.title.clone()).of(other.person).size(size).into_any_element(),
        (ChatKind::Direct, _) => Avatar::new(chat.title.clone()).size(size).into_any_element(),
        (_, []) => emblem("💬", &chat.title, size),
        (_, [first, second, ..]) => {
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
                        .child(Avatar::new(second.name.clone()).of(second.person).size(small)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(-1.))
                        .bottom(px(-1.))
                        .p(px(1.5))
                        .rounded_full()
                        .bg(rim)
                        .child(Avatar::new(first.name.clone()).of(first.person).size(small)),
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
        .rounded(size * 0.34)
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

/// The face of a member, which is a light for the AI.
pub fn member_face(id: u64, member: &MemberView, size: Pixels) -> AnyElement {
    match member.role {
        MemberRole::Ai => ai_face(id, size, false),
        _ => Avatar::new(member.name.clone()).of(member.person).size(size).into_any_element(),
    }
}

pub fn ai_face(id: u64, size: Pixels, is_working: bool) -> AnyElement {
    let light = Light::new(("ai-face", id), size * 0.72).working(is_working);
    div().flex().flex_none().items_center().justify_center().size(size).child(light).into_any_element()
}
