//! Who is in a chat, in a small window of its own next to it.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{ModelPicker, edit_group, remove_from_group, show, thing};
use hub_client::{
    messenger::{Address, ChatKind, ChatView, HomeAi, HomeView, MemberRole, MemberView, Reach, Wish},
    protocol::Circle,
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, FORM_PICTURE, FormGroup, Icon, Kind, Picked, RightClickMenu, StyledText, Sure,
    dialog_content, form_item, form_row, menu, open_one_beside, smooth,
};
use hub_views::{chat::others, models::picker::Place};
use uuid::Uuid;

use crate::{
    assistants::{self, Model},
    calls::MeetingLink,
    chats::Chats,
    deeds::{describe, group_of, leave},
    faces::{face, member_face},
    group::not_there,
    page::window_of,
    start::{AddPeople, SafetyNumber, ai_switch},
};

pub struct Details {
    chats: Entity<Chats>,
    chat: Uuid,
    /// Which model the assistant of this home uses here, while it is in the chat.
    model: Option<Entity<ModelPicker>>,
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
                Self { chats, chat, model: None }
            })
        };
        open_one_beside(window_of(chat), title, px(400.), make, window, cx);
    }

    /// The model that the assistant of this home uses here, with who reads the messages for that and who pays.
    fn model(&mut self, chat: &ChatView, cx: &mut Context<Self>) -> Model {
        let is_here = chat.my_home().is_some_and(|home| matches!(home.ai, HomeAi::Here(_)));
        if !is_here || !chat.can_be_changed() {
            self.model = None;
            return Model { row: Some(smooth("model").into_any_element()), about: None };
        }
        let place = Place::Chat(chat.id);
        let picker = self.model.get_or_insert_with(|| {
            let picker = cx.new(|cx| ModelPicker::new(place, cx).in_row());
            cx.observe(&picker, |_, _, cx| cx.notify()).detach();
            picker
        });
        let about = picker.read(cx).about(chat.has_guests());
        let row = about.is_some().then(|| form_row("Model", picker.clone(), cx));
        Model { row: Some(smooth("model").children(row).into_any_element()), about }
    }

    fn member(&self, index: usize, member: &MemberView, chat: &ChatView, cx: &mut Context<Self>) -> impl IntoElement {
        // Everyone at home can change a group, so there is nobody to point out.
        let has_admins = chat.kind == ChatKind::Group && chat.group.is_none() && chat.guest_of.is_none();
        let words = match member.role {
            MemberRole::Admin if has_admins => "Admin",
            _ => "",
        };
        let words = [member.home.as_deref().unwrap_or_default(), words];
        let words = words.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ");
        let name = if member.is_me { format!("{} (you)", member.name) } else { member.name.clone() };
        let (options, run) = acts(member, chat, cx);
        let more = (!options.is_empty()).then(|| {
            let trigger = Button::icon_only(("member", index), Icon::More, format!("Options for {}", member.name));
            menu(("member-menu", index), trigger, Anchor::TopRight, options.clone(), run.clone())
        });
        let face = member_face(index as u64, member, FORM_PICTURE, cx);
        let face = div().flex_none().when(member.reach != Reach::Here, |this| this.opacity(0.5)).child(face);
        form_item(face, name, words, cx).children(more).right_click_menu(move |_, _| (options.clone(), run.clone()))
    }

    /// Whoever somebody writes with alone. What can be done is there as buttons, because there is only this one.
    fn contact(&self, member: &MemberView, chat: &ChatView, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let (options, run) = acts(member, chat, cx);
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
            div().px(CARD_EDGE).text_note(&style).child(words)
        });
        let group = group_of(&chat, cx);
        // The people of the home whose group it is look after it.
        let is_theirs = chat.guest_of.is_some();
        let who = match others(&chat).next().filter(|_| !is_group) {
            Some(other) => self.contact(other, &chat, cx).into_any_element(),
            None => {
                // Those of a chat between homes have a list of their own below.
                let is_here = |member: &&MemberView| member.role != MemberRole::Ai;
                let members = chat.members.iter().filter(is_here).enumerate();
                let members = members.map(|(index, member)| {
                    (member.address.mark(), self.member(index, member, &chat, cx).into_any_element())
                });
                FormGroup::new().in_order("members", members.collect::<Vec<_>>()).into_any_element()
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
                .children((can_change && !is_theirs).then_some(rename))
        });
        let not_there = not_there(&chat, cx);
        let model = self.model(&chat, cx);
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .children(head)
            .child(who)
            .children(not_there)
            .children(other_rules)
            .when(can_change, |this| {
                let assistants = match chat.homes.as_slice() {
                    &[HomeView { key: home, .. }] => {
                        let change = move |this: &mut Self, on, cx: &mut Context<Self>| {
                            this.chats.read(cx).change(id, Wish::Ai { home, on });
                        };
                        ai_switch(chat.has_ai(), group.is_some(), model, cx, change).into_any_element()
                    }
                    _ => assistants::list(&chat, model, cx),
                };
                this.child(assistants).child(MeetingLink::new(&chat))
            });
        let below = (is_group && !chat.gone).then(|| {
            let is_ours = group.is_some();
            let add = Button::new("add-people", if is_ours { "Add or remove people" } else { "Add people" });
            let add = add.icon(Icon::PersonAdd).on_click(move |_, window, cx| match group.clone() {
                Some(group) => edit_group(group, window, cx),
                None => AddPeople::ask(id, window, cx),
            });
            let go = Button::new("leave", if is_ours { "Leave group" } else { "Leave chat" });
            let go = go.icon(Icon::SignOut).kind(Kind::Subtle);
            div()
                .flex()
                .items_center()
                .pt(px(18.))
                .children((can_change && !is_theirs).then_some(add))
                .child(div().flex_1())
                .child(go.on_click(move |_, window, cx| leave(id, window, cx)))
        });
        div().flex().flex_col().child(dialog_content(content, window, cx)).children(below)
    }
}

#[derive(Clone)]
enum Act {
    Person,
    Check,
    MakeAdmin,
    Remove,
    /// Out of the group at home whose chat it is.
    TakeOut(Circle),
}

/// What can be done about somebody in a chat.
fn acts(
    member: &MemberView,
    chat: &ChatView,
    cx: &App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>) {
    let mut all = Vec::new();
    if member.person.is_some() {
        all.push((Picked::from("View profile").icon(Icon::Person), Act::Person));
    }
    if !member.is_me && !chat.gone {
        all.push((Picked::from("Verify safety number").icon(Icon::Shield), Act::Check));
        let is_admin = chat.me().is_some_and(|me| me.role == MemberRole::Admin);
        if chat.kind == ChatKind::Group && is_admin && chat.can_be_changed() {
            // Who is in a group at home is the same everywhere, so somebody is taken out of all of it.
            let is_in_group = chat.group.is_some() && member.home.is_none();
            if let Some(group) = group_of(chat, cx).filter(|_| is_in_group) {
                all.push((Picked::from("Remove from group").icon(Icon::Close).divided(), Act::TakeOut(group)));
            } else if chat.group.is_none() && member.role == MemberRole::Member {
                all.push((Picked::from("Make admin").icon(Icon::Key), Act::MakeAdmin));
            }
            if !is_in_group {
                all.push((Picked::from("Remove from chat").icon(Icon::Close).divided(), Act::Remove));
            }
        }
    }
    let (options, acts): (Vec<_>, Vec<Act>) = all.into_iter().unzip();
    let (id, address, name, person) = (chat.id, member.address, member.name.clone(), member.person);
    let run = move |picked: usize, window: &mut Window, cx: &mut App| {
        if let Some(act) = acts.get(picked).cloned() {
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
            Self::TakeOut(group) => {
                if let Some(person) = person {
                    remove_from_group(&group, person, window, cx);
                }
            }
            Self::MakeAdmin => chats.read(cx).change(chat, Wish::MakeAdmin(who)),
            Self::Remove => {
                let remove = move |cx: &mut App| chats.read(cx).change(chat, Wish::Remove(who));
                let words = "They keep the messages they've already received, but won't get new ones.";
                let title = format!("Remove {name} from this chat?");
                Sure::lose(title, words, "Remove", remove, window, cx);
            }
        }
    }
}
