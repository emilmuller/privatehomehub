//! Who a chat is with, as a picture.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Pixels};
use hub_app::several_faces;
use hub_client::messenger::{ChatKind, ChatView, Emblem, MemberRole, MemberView};
use hub_ui::{Avatar, Faces, GROUP, emoji_face};
use hub_views::chat::{names_in, others};

use crate::assistants::ai_face;

/// The other person, or the photo or the emoji of a group, or a few of those in it.
pub fn face(chat: &ChatView, size: Pixels, cx: &App) -> AnyElement {
    if Faces::knows(chat.id, cx) {
        return Avatar::new(chat.title.clone()).of(chat.id).size(size).round(GROUP).into_any_element();
    }
    if let Emblem::Emoji(emoji) = &chat.emblem {
        return emoji_face(emoji, &chat.title, size);
    }
    if chat.kind == ChatKind::Direct {
        let person = others(chat).next().and_then(|other| other.person);
        return Avatar::new(chat.title.clone()).of(person).size(size).into_any_element();
    }
    several_faces(&names_in(chat), &chat.title, size, cx)
}

/// The face of a member.
pub fn member_face(id: u64, member: &MemberView, size: Pixels, cx: &App) -> AnyElement {
    match member.role {
        MemberRole::Ai => ai_face(id, member.home.as_deref(), size, Default::default(), cx),
        _ => Avatar::new(member.name.clone()).of(member.person).size(size).into_any_element(),
    }
}
