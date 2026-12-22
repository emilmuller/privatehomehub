//! What there is to know and to change about a chat, on its right side.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, FontWeight, Window, div, px};
use hub_client::messenger::{Address, ChatKind, ChatView, Content, MemberRole, Wish};
use hub_ui::{ActiveStyle, Button, Icon, Picked, StyledText, glass, menu};
use uuid::Uuid;

use crate::{
    chats::Chats,
    faces::{face, member_face},
    page::Messages,
    start::{AddPeople, Describe, SafetyNumber, Sure, ai_switch},
};

pub const WIDTH: f32 = 300.;

pub fn details(chat: &ChatView, cx: &gpui_kit::Context<Messages>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let id = chat.id;
    let is_group = chat.kind == ChatKind::Group;
    let can_change = !chat.gone;
    let is_admin = chat.me().is_some_and(|me| me.role == MemberRole::Admin);

    let members = chat.members.iter().enumerate().map(|(index, member)| {
        let words = match (member.role, member.is_me) {
            (MemberRole::Ai, _) => "Reads along and helps",
            (MemberRole::Admin, _) if is_group => "Looks after this chat",
            _ => "",
        };
        let name = if member.is_me { format!("{} (you)", member.name) } else { member.name.clone() };
        let mut options = vec![Picked::from("Check that it is them").icon(Icon::Shield)];
        let mut acts = vec![Act::Check];
        if is_group && is_admin && member.role != MemberRole::Ai {
            if member.role == MemberRole::Member {
                options.push(Picked::from("Let them look after the chat").icon(Icon::Key));
                acts.push(Act::MakeAdmin);
            }
            options.push(Picked::from("Take out of the chat").icon(Icon::Close).divided());
            acts.push(Act::Remove);
        }
        let (address, full_name) = (member.address, member.name.clone());
        let more = (!member.is_me && member.role != MemberRole::Ai && can_change).then(|| {
            menu(
                ("member-menu", index),
                Button::icon_only(("member", index), Icon::More, format!("More about {}", member.name)),
                gpui_kit::Anchor::TopRight,
                options,
                move |picked, window, cx| {
                    if let Some(act) = acts.get(picked) {
                        act.run(id, address, &full_name, window, cx);
                    }
                },
            )
        });
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(6.))
            .child(member_face(index as u64, member, px(36.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).font_weight(FontWeight::MEDIUM).truncate().child(name))
                    .when(!words.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(words))),
            )
            .children(more)
    });

    let describe = {
        let title = if is_group && has_own_title(chat) { chat.title.clone() } else { String::new() };
        let emoji = chat.emoji.clone();
        Button::new("describe", "Name and picture")
            .icon(Icon::Edit)
            .on_click(move |_, window, cx| Describe::ask(id, title.clone(), emoji.clone(), window, cx))
    };
    let radius = style.metrics.card_radius;
    div()
        .relative()
        .w(px(WIDTH - 12.))
        .h_full()
        .rounded(radius)
        .child(glass(radius))
        .child(
            div()
                .id("details")
                .relative()
                .size_full()
                .overflow_y_scroll()
                .p(px(18.))
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(px(10.))
                        .gap(px(12.))
                        .child(face(chat, px(88.), cx))
                        .child(div().text_subtitle(&style).text_center().child(chat.title.clone()))
                        .when(is_group && can_change, |this| this.child(describe)),
                )
                .when(can_change, |this| {
                    this.child(ai_switch(chat.has_ai(), cx, move |this: &mut Messages, on, cx| {
                        this.chats().read(cx).change(id, Wish::Ai(on));
                    }))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .pb(px(4.))
                                .child(div().flex_1().text_caption(&style).text_color(c.text_tertiary).child(
                                    match chat.members.len() {
                                        1 => "Only you".to_owned(),
                                        count => format!("{count} in this chat"),
                                    },
                                ))
                                .when(is_group && can_change, |this| {
                                    this.child(
                                        Button::icon_only("add-people", Icon::PersonAdd, "Add people")
                                            .on_click(move |_, window, cx| AddPeople::ask(id, window, cx)),
                                    )
                                }),
                        )
                        .children(members.collect::<Vec<_>>()),
                )
                .when(is_group && can_change, |this| {
                    this.child(Button::new("leave", "Leave this chat").icon(Icon::SignOut).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let chats = this.chats().clone();
                            let leave = move |cx: &mut App| chats.read(cx).say(id, Content::Leave);
                            let words = "The others see that you left, and only they can add you again. You can still \
                                         look back at what was said until then.";
                            Sure::ask("Leave this chat?", words, "Leave", "Stay", leave, window, cx);
                        },
                    )))
                }),
        )
        .into_any_element()
}

/// Whether somebody named the group, instead of it being called after those in it.
fn has_own_title(chat: &ChatView) -> bool {
    let names: Vec<&str> = crate::faces::others(chat).map(|member| crate::rows::first_name(&member.name)).collect();
    chat.title != names.join(", ") && !names.is_empty()
}

#[derive(Clone, Copy)]
enum Act {
    Check,
    MakeAdmin,
    Remove,
}

impl Act {
    fn run(self, chat: Uuid, who: Address, name: &str, window: &mut Window, cx: &mut App) {
        let chats = Chats::of(cx);
        match self {
            Self::Check => {
                if let Some(number) = chats.read(cx).safety_number(who.account) {
                    SafetyNumber::show(name, number, window, cx);
                }
            }
            Self::MakeAdmin => chats.read(cx).change(chat, Wish::MakeAdmin(who)),
            Self::Remove => {
                let remove = move |cx: &mut App| chats.read(cx).change(chat, Wish::Remove(who));
                let words = "What was said before stays on their devices, but nothing new gets there.";
                let title = format!("Take {name} out of the chat?");
                Sure::ask(title, words, "Take out", "Cancel", remove, window, cx);
            }
        }
    }
}
