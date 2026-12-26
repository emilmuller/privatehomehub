//! Who is in a chat, in a small window of its own next to it.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, FontWeight, SharedString, Window, div, px};
use hub_app::{show, thing};
use hub_calls_ui::MeetingLink;
use hub_client::messenger::{Address, ChatKind, ChatView, HomeView, MemberRole, MemberView, Reach, Wish};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, Picked, RightClickMenu, StyledText, Sure, dialog_content, menu, open_one_beside,
};
use uuid::Uuid;

use crate::{
    assistants,
    chats::Chats,
    deeds::{describe, leave},
    faces::{face, member_face, others},
    page::window_of,
    start::{AddPeople, SafetyNumber, ai_switch},
};

pub struct Details {
    chats: Entity<Chats>,
    chat: Uuid,
}

impl Details {
    pub fn show(chat: Uuid, window: &mut Window, cx: &mut App) {
        let chats = Chats::of(cx);
        let Some(view) = chats.read(cx).view().chat(chat).cloned() else { return };
        let title: SharedString = match others(&view).next().filter(|_| view.kind == ChatKind::Direct) {
            Some(_) => "Contact info".into(),
            None => "Members".into(),
        };
        let make = move |_: &mut Window, cx: &mut App| {
            cx.new(|cx| {
                cx.observe(&chats, |_, _, cx| cx.notify()).detach();
                Self { chats, chat }
            })
        };
        open_one_beside(window_of(chat), title, px(400.), make, window, cx);
    }

    fn member(&self, index: usize, member: &MemberView, chat: &ChatView, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_group = chat.kind == ChatKind::Group;
        let words = match member.role {
            MemberRole::Admin if is_group => "Admin",
            _ => "",
        };
        let words = [member.home.as_deref().unwrap_or_default(), words];
        let words = words.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ");
        let name = if member.is_me { format!("{} (you)", member.name) } else { member.name.clone() };
        let (options, run) = acts(member, chat);
        let more = (!options.is_empty()).then(|| {
            let trigger = Button::icon_only(("member", index), Icon::More, format!("Options for {}", member.name));
            menu(("member-menu", index), trigger, Anchor::TopRight, options.clone(), run.clone())
        });
        let face = member_face(index as u64, member, px(36.), cx);
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(6.))
            .right_click_menu(move |_, _| (options.clone(), run.clone()))
            .child(div().when(member.reach != Reach::Here, |this| this.opacity(0.5)).child(face))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).font_weight(FontWeight::MEDIUM).truncate().child(name))
                    .when(!words.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(words))),
            )
            .children(more)
    }

    /// Whoever somebody writes with alone. What can be done is there as buttons, because there is only this one.
    fn contact(&self, member: &MemberView, chat: &ChatView, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let (options, run) = acts(member, chat);
        let buttons = options.into_iter().enumerate().map(|(index, option)| {
            let run = run.clone();
            option.button(("act", index)).on_click(move |_, window, cx| run(index, window, cx))
        });
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(member_face(0, member, px(84.), cx))
            .child(div().pt(px(12.)).max_w_full().truncate().text_title(&style).child(member.name.clone()))
            .children(member.home.clone().map(|home| div().text_caption(&style).truncate().child(home)))
            .child(div().pt(px(14.)).flex().flex_wrap().justify_center().gap(px(8.)).children(buttons))
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Some(chat) = self.chats.read(cx).view().chat(self.chat).cloned() else {
            return div().text_body(&style).child("This chat no longer exists.");
        };
        let id = chat.id;
        let is_group = chat.kind == ChatKind::Group;
        let can_change = chat.can_be_changed();
        let other_rules = chat.has_other_rules.then(|| {
            let words = "Some settings of this chat aren't available because this version of the app doesn't \
                         support them. An update may add them.";
            div().text_caption(&style).child(words)
        });
        let who = match others(&chat).next().filter(|_| !is_group) {
            Some(other) => self.contact(other, &chat, cx).into_any_element(),
            None => {
                // Those of a chat between homes have a list of their own below.
                let is_here = |member: &&MemberView| member.role != MemberRole::Ai;
                let members = chat.members.iter().filter(is_here).enumerate();
                let members: Vec<_> =
                    members.map(|(index, member)| self.member(index, member, &chat, cx).into_any_element()).collect();
                div().flex().flex_col().children(members).into_any_element()
            }
        };
        let head = is_group.then(|| {
            let rename = Button::new("describe", "Edit").icon(Icon::Edit);
            let rename = rename.on_click(move |_, window, cx| describe(id, window, cx));
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(face(&chat, px(52.), cx))
                .child(div().flex_1().min_w_0().truncate().text_subtitle(&style).child(chat.title.clone()))
                .children(can_change.then_some(rename))
        });
        let content = div().flex().flex_col().gap(px(18.)).children(head).child(who).children(other_rules).when(
            can_change,
            |this| {
                let assistants = match chat.homes.as_slice() {
                    &[HomeView { key: home, .. }] => ai_switch(chat.has_ai(), cx, move |this: &mut Self, on, cx| {
                        this.chats.read(cx).change(id, Wish::Ai { home, on });
                    })
                    .into_any_element(),
                    _ => assistants::list(&chat, cx),
                };
                this.child(assistants).child(MeetingLink::new(&chat))
            },
        );
        let below = (is_group && !chat.gone).then(|| {
            let add = Button::new("add-people", "Add people").icon(Icon::PersonAdd);
            let go = Button::new("leave", "Leave chat").icon(Icon::SignOut).kind(Kind::Subtle);
            div()
                .flex()
                .items_center()
                .pt(px(18.))
                .when(can_change, |this| this.child(add.on_click(move |_, window, cx| AddPeople::ask(id, window, cx))))
                .child(div().flex_1())
                .child(go.on_click(move |_, window, cx| leave(id, window, cx)))
        });
        div().flex().flex_col().child(dialog_content(content, window, cx)).children(below)
    }
}

#[derive(Clone, Copy)]
enum Act {
    Person,
    Check,
    MakeAdmin,
    Remove,
}

/// What can be done about somebody in a chat.
fn acts(
    member: &MemberView,
    chat: &ChatView,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>) {
    let mut all = Vec::new();
    if member.person.is_some() {
        all.push((Picked::from("View profile").icon(Icon::Person), Act::Person));
    }
    if !member.is_me && !chat.gone {
        all.push((Picked::from("Verify safety number").icon(Icon::Shield), Act::Check));
        let is_admin = chat.me().is_some_and(|me| me.role == MemberRole::Admin);
        if chat.kind == ChatKind::Group && is_admin && chat.can_be_changed() {
            if member.role == MemberRole::Member {
                all.push((Picked::from("Make admin").icon(Icon::Key), Act::MakeAdmin));
            }
            all.push((Picked::from("Remove from chat").icon(Icon::Close).divided(), Act::Remove));
        }
    }
    let (options, acts): (Vec<_>, Vec<Act>) = all.into_iter().unzip();
    let (id, address, name, person) = (chat.id, member.address, member.name.clone(), member.person);
    let run = move |picked: usize, window: &mut Window, cx: &mut App| {
        if let Some(act) = acts.get(picked) {
            act.run(id, address, person, &name, window, cx);
        }
    };
    (options, run)
}

impl Act {
    fn run(self, chat: Uuid, who: Address, person: Option<Uuid>, name: &str, window: &mut Window, cx: &mut App) {
        let chats = Chats::of(cx);
        match self {
            Self::Person => {
                if let Some(person) = person.and_then(|person| thing(&format!("people:{person}"), cx)) {
                    show(person, cx);
                }
            }
            Self::Check => {
                if let Some(number) = chats.read(cx).safety_number(who) {
                    SafetyNumber::show(name, number, window, cx);
                }
            }
            Self::MakeAdmin => chats.read(cx).change(chat, Wish::MakeAdmin(who)),
            Self::Remove => {
                let remove = move |cx: &mut App| chats.read(cx).change(chat, Wish::Remove(who));
                let words = "They keep the messages they've already received, but won't get new ones.";
                let title = format!("Remove {name} from this chat?");
                Sure::ask(title, words, "Remove", "Cancel", remove, window, cx);
            }
        }
    }
}
