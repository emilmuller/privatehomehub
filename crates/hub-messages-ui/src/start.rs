//! Starting a chat or a meeting, and adding people to a chat. Groups are in `group`.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, ClickEvent, Context, Div, ElementId, Entity, Focusable, FontWeight, Role,
    SharedString, Stateful, Subscription, Toggled, Window, div, px,
};
use hub_app::HomeAssistant;
use hub_client::{
    messenger::{Address, ChatView, HomeAi, HomeView, Wish},
    protocol::{HubKey, chats::Contact},
};
use hub_ui::{
    ActiveStyle, Asked, AssistantIcon, Avatar, Button, Field, Icon, Kind, StyledText, close_dialog, dialog_buttons,
    dialog_content, on_off, open_dialog, pt, smooth, switch,
};
use uuid::Uuid;

use crate::{
    assistants,
    chats::Chats,
    emblem::{EmblemChoice, choose_emblem, save_emblem},
    faces::names_in,
    group::new_group,
    rows::first_name,
};

/// What the AI does in a chat, in words everybody understands.
const WITH_AI: &str = "It can read this chat on your hub, replies when it can help, and remembers what's worth keeping \
     for the people in it. Everyone can see and delete what it remembers. If someone has something to do, it goes on \
     their own list in To-do, where only they can see it.";
const WITH_AI_IN_A_GROUP: &str = "It can read this chat on your hub, and replies when it can help. It can use and add \
     to the group's events, files and wiki pages, and remembers what's worth keeping. Everyone in the group can see and \
     delete what it remembers. If someone has something to do, it goes on their own list in To-do, where only they can \
     see it.";
const WITHOUT_AI: &str = "Only the people in the chat can read the messages.";

const MEETING: &str = "Meeting";

/// What was chosen about the AI of each home in a chat that does not exist yet.
#[derive(Default)]
pub struct WhichAis {
    chosen: HashMap<HubKey, bool>,
    /// The chat belongs to a group at home.
    of_a_group: bool,
}

impl WhichAis {
    pub fn of_a_group() -> Self {
        Self { of_a_group: true, ..Self::default() }
    }

    /// The AI takes part from the beginning if everybody lives here. People of other homes did not choose it, and it runs
    /// on a computer that is not theirs, so somebody has to want it there.
    pub fn is_wanted(&self, home: HubKey, me: Address, others: &[Address]) -> bool {
        let is_at_home = || home == me.home && others.iter().all(|who| who.home == me.home);
        self.chosen.get(&home).copied().unwrap_or_else(is_at_home)
    }

    /// Asks the other homes for their AIs that somebody wants in a new chat. The one of this home is there already.
    pub fn ask_for_others(&self, chat: Uuid, me: Address, others: &[Address], chats: &Chats) {
        let mut homes: Vec<HubKey> = others.iter().map(|who| who.home).filter(|home| *home != me.home).collect();
        homes.sort_unstable();
        homes.dedup();
        for home in homes.into_iter().filter(|home| self.is_wanted(*home, me, others)) {
            chats.change(chat, Wish::Ai { home, on: true });
        }
    }

    /// Asks for the AI of every home with somebody in the chat. `of` finds this in the view that shows it.
    pub fn draw<V: 'static>(
        &self,
        contacts: &[Contact],
        me: Address,
        others: &[Address],
        of: impl Fn(&mut V) -> &mut Self + Copy + 'static,
        cx: &Context<V>,
    ) -> AnyElement {
        let mut homes: Vec<HomeView> = Vec::new();
        for who in std::iter::once(&me).chain(others) {
            let contact = contacts.iter().find(|contact| contact.address == *who);
            if let Some(contact) = contact.filter(|_| homes.iter().all(|home| home.key != who.home)) {
                let (name, is_mine) = (contact.home.clone(), who.home == me.home);
                homes.push(HomeView { key: who.home, name, is_mine, ai: HomeAi::Not });
            }
        }
        if homes.len() < 2 {
            let choose = move |this: &mut V, on, cx: &mut Context<V>| {
                of(this).chosen.insert(me.home, on);
                cx.notify();
            };
            return ai_switch(self.is_wanted(me.home, me, others), self.of_a_group, cx, choose).into_any_element();
        }
        let rows = homes.iter().enumerate().map(|(index, home)| {
            let (key, on) = (home.key, self.is_wanted(home.key, me, others));
            let words = match (home.is_mine, on) {
                (true, true) => "Can read this chat from the start".to_owned(),
                (false, true) if homes.len() > 2 => "Joins when every other home allows it".to_owned(),
                (false, true) => format!("Joins when {} allows it", home.name),
                (_, false) => "Not in this chat".to_owned(),
            };
            let name = if home.is_mine { HomeAssistant::name(cx) } else { "Assistant".into() };
            let include = format!("Include {}", assistants::called(&name, assistants::whose(home)));
            let this = cx.weak_entity();
            let choice = on_off(("assistant-of", index), include, on, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    of(this).chosen.insert(key, on);
                    cx.notify();
                });
            });
            assistants::row(index, &name, home, on, &words, cx).child(choice)
        });
        assistants::card(rows.collect(), None, cx)
    }
}

/// Starts a chat with one person, or leads to a new group.
pub struct NewChat {
    chats: Entity<Chats>,
    chosen: Option<Address>,
    with_ai: WhichAis,
    /// The window that asked. A new chat opens there.
    from: AnyWindowHandle,
    started: Rc<Started>,
    _changes: Subscription,
}

type Started = dyn Fn(Uuid, &mut Window, &mut App);

impl NewChat {
    /// Asks who to talk to. `chosen` is somebody who is picked already.
    pub fn ask(
        chosen: Option<Address>,
        started: impl Fn(Uuid, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let from = window.window_handle();
        let make = move |_: &mut Window, cx: &mut Context<Self>| {
            let chats = Chats::of(cx);
            let _changes = cx.observe(&chats, |_, _, cx| cx.notify());
            Self { chats, chosen, with_ai: WhichAis::default(), from, started: Rc::new(started), _changes }
        };
        open_dialog("New chat", px(460.), |window, cx| cx.new(|cx| make(window, cx)), window, cx);
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(who), Some(me)) = (self.chosen, self.chats.read(cx).me()) else { return };
        let mine = self.with_ai.is_wanted(me.home, me, &[who]);
        let started = self.chats.update(cx, |chats, cx| {
            let chat = chats.start(who, mine, cx)?;
            self.with_ai.ask_for_others(chat, me, &[who], chats);
            Some(chat)
        });
        let Some(chat) = started else { return };
        close_dialog(window, cx);
        let (from, started) = (self.from, self.started.clone());
        cx.defer(move |cx| drop(from.update(cx, |_, window, cx| started(chat, window, cx))));
    }

    /// Asks for a group instead, with whoever is picked already.
    fn to_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.chosen.into_iter().collect();
        close_dialog(window, cx);
        let (from, started) = (self.from, self.started.clone());
        cx.defer(move |cx| {
            let _ = from.update(cx, |_, window, cx| {
                new_group(chosen, move |id, window, cx| started(id, window, cx), window, cx)
            });
        });
    }
}

impl Render for NewChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let chats = self.chats.read(cx);
        let me = chats.me();
        let contacts = chats.view().contacts.clone();
        let has_ai = contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some());
        let others = contacts.iter().filter(|contact| !contact.is_ai() && Some(contact.address) != me);
        let pick = |this: &mut Self, who: Address, _: &mut Window, _: &mut Context<Self>| {
            this.chosen = (this.chosen != Some(who)).then_some(who);
        };
        let people = to_choose(others, me, self.chosen.as_slice(), cx, pick);
        let label = match self.chosen {
            Some(one) => {
                let name = contacts.iter().find(|contact| contact.address == one).map(|contact| contact.name.clone());
                format!("Message {}", first_name(&name.unwrap_or_default()))
            }
            None => "Start chat".into(),
        };
        let group = choice_row("new-group", "New group", "With its own chat, files, photos and calendars", cx)
            .on_click(cx.listener(|this, _, window, cx| this.to_group(window, cx)));
        let nobody = people.is_empty().then(|| {
            let words = "There's no one else at home yet. Invite people under People.";
            div().text_body(&style).text_color(c.text_secondary).child(words)
        });
        let ais = me.filter(|_| has_ai && self.chosen.is_some());
        let ais = ais.map(|me| {
            self.with_ai.draw(&contacts, me, self.chosen.as_slice(), |this: &mut Self| &mut this.with_ai, cx)
        });
        let content = div()
            .flex()
            .flex_col()
            .child(div().flex().flex_col().gap(px(2.)).child(group).children(people))
            .children(nobody.map(|words| div().pt(px(12.)).child(words)))
            .child(smooth("ais").in_gap(px(0.)).children(ais.map(|ais| div().pt(px(18.)).child(ais))));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("start", label)
                .primary()
                .needs(self.chosen.is_none().then_some("Select someone"))
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            Button::cancel("cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

/// A meeting is a call in a chat of its own, to which people without an account can be invited with a link.
pub struct NewMeeting {
    chats: Entity<Chats>,
    chosen: Vec<Address>,
    name: Entity<InputState>,
    _changes: [Subscription; 2],
}

impl NewMeeting {
    pub fn ask(window: &mut Window, cx: &mut App) {
        let make = |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx: &mut Context<Self>| {
                let chats = Chats::of(cx);
                let name = cx.new(|cx| InputState::new(window, cx).placeholder(MEETING));
                let changes = [
                    cx.observe(&chats, |_, _, cx| cx.notify()),
                    cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                        if let InputEvent::PressEnter { .. } = event {
                            this.start(window, cx);
                        }
                    }),
                ];
                Self { chats, chosen: Vec::new(), name, _changes: changes }
            });
            let focus = view.read(cx).name.read(cx).focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_dialog("New meeting", px(440.), make, window, cx);
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let name = if name.is_empty() { MEETING.to_owned() } else { name };
        let started = self.chats.update(cx, |chats, cx| chats.start_meeting(&self.chosen, &name, cx));
        let Some(chat) = started else { return };
        close_dialog(window, cx);
        cx.defer(move |cx| hub_calls_ui::meet(chat, true, cx));
    }
}

impl Render for NewMeeting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let chats = self.chats.read(cx);
        let me = chats.me();
        let contacts = chats.view().contacts.clone();
        let others = contacts.iter().filter(|contact| !contact.is_ai() && Some(contact.address) != me);
        let people =
            to_choose(others, me, &self.chosen, cx, |this: &mut Self, who, _, _| toggle(&mut this.chosen, who));
        let words = "Copy the meeting link during the call to invite anyone else. They join from a browser, without \
                     an account, once you admit them.";
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(Field::new(&self.name, "Name"))
            .child(div().flex().flex_col().gap(px(2.)).children(people))
            .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(words));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("start", "Start meeting")
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            Button::cancel("cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

/// Lets the AI into a chat or sends it away, with what that means.
pub fn ai_switch<V: 'static, F: Fn(&mut V, bool, &mut Context<V>) + 'static>(
    on: bool,
    of_a_group: bool,
    cx: &Context<V>,
    change: F,
) -> impl IntoElement + use<V, F> {
    let style = cx.style();
    let c = &style.colors;
    let this = cx.weak_entity();
    let words = match (on, of_a_group) {
        (true, true) => WITH_AI_IN_A_GROUP,
        (true, false) => WITH_AI,
        (false, _) => WITHOUT_AI,
    };
    div()
        .flex()
        .gap(px(14.))
        .p(px(16.))
        .rounded(px(18.))
        .bg(c.subtle_hover)
        .border_1()
        .border_color(c.divider)
        .child(
            div().pt(px(3.)).opacity(if on { 1. } else { 0.4 }).child(AssistantIcon::new("ai-switch-light", px(24.))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(switch("with-ai", format!("Include {}", HomeAssistant::called(cx)), on, cx, move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| change(this, on, cx));
                }))
                .child(div().text_caption(&style).child(words)),
        )
}

pub fn toggle<T: PartialEq>(chosen: &mut Vec<T>, one: T) {
    match chosen.iter().position(|other| *other == one) {
        Some(place) => drop(chosen.remove(place)),
        None => chosen.push(one),
    }
}

/// People to pick, first those at home and then those of each other home, under its name.
pub fn to_choose<'a, V: 'static>(
    people: impl Iterator<Item = &'a Contact>,
    me: Option<Address>,
    chosen: &[Address],
    cx: &Context<V>,
    pick: impl Fn(&mut V, Address, &mut Window, &mut Context<V>) + Copy + 'static,
) -> Vec<AnyElement> {
    let mut homes: Vec<(HubKey, &str, Vec<&Contact>)> = Vec::new();
    for contact in people {
        match homes.iter_mut().find(|(home, ..)| *home == contact.address.home) {
            Some((.., people)) => people.push(contact),
            None => homes.push((contact.address.home, &contact.home, vec![contact])),
        }
    }
    homes.sort_by_key(|(home, name, _)| (me.is_none_or(|me| me.home != *home), name.to_lowercase()));
    let only_here = homes.iter().all(|(home, ..)| me.is_some_and(|me| me.home == *home));
    let mut rows = Vec::new();
    for (index, (_, name, people)) in homes.into_iter().enumerate() {
        if !only_here {
            rows.push(home_line(name, index > 0, cx));
        }
        rows.extend(people.into_iter().map(|contact| {
            let who = contact.address;
            let pick = cx.listener(move |this: &mut V, _: &ClickEvent, window, cx| {
                pick(this, who, window, cx);
                cx.notify();
            });
            let note = contact.identity.is_none().then_some(NOT_YET);
            let row = person(who.mark(), &contact.name, contact.person, note, chosen.contains(&who), cx);
            row.when(note.is_some(), |this| this.opacity(0.5)).on_click(pick).into_any_element()
        }));
    }
    rows
}

pub const NOT_YET: &str = "Hasn't opened the app yet";

/// The name of a home above the people in it.
pub fn home_line(name: &str, is_below: bool, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .px(px(12.))
        .pt(px(if is_below { 12. } else { 0. }))
        .pb(px(2.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_caption(&style)
        .text_color(style.colors.text_tertiary)
        .child(Icon::Home.size(px(14.)).text_color(style.colors.text_tertiary))
        .child(div().min_w_0().truncate().child(name.to_owned()))
        .into_any_element()
}

/// Something else to do in a list of people to pick, drawn like one of them.
fn choice_row(id: &'static str, name: &'static str, note: &'static str, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let sign = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(40.))
        .rounded_full()
        .bg(c.selected)
        .child(Icon::Named("group").size(px(20.)).text_color(c.accent_text));
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(16.))
        .hover(|this| this.bg(c.subtle_hover))
        .child(sign)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).truncate().child(name))
                .child(div().text_caption(&style).text_color(c.text_secondary).child(note)),
        )
        .child(Icon::ChevronRight.size(px(16.)).text_color(c.text_tertiary))
}

/// Somebody to pick, with a few words under the name.
pub fn person(
    id: Uuid,
    name: &str,
    person: Option<Uuid>,
    note: Option<&str>,
    is_chosen: bool,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    div()
        .id(ElementId::Uuid(id))
        .role(Role::CheckBox)
        .aria_label(name.to_owned())
        .aria_toggled(if is_chosen { Toggled::True } else { Toggled::False })
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(16.))
        .when(is_chosen, |this| this.bg(c.selected))
        .when(!is_chosen, |this| this.hover(|this| this.bg(c.subtle_hover)))
        .child(Avatar::new(name.to_owned()).of(person).size(px(40.)))
        .child(
            div().flex_1().min_w_0().child(div().text_strong(&style).truncate().child(name.to_owned())).children(
                note.map(|note| div().text_caption(&style).text_color(c.text_secondary).child(note.to_owned())),
            ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_full()
                .border_1()
                .border_color(if is_chosen { c.accent } else { c.field_edge })
                .when(is_chosen, |this| this.bg(c.accent).child(Icon::Check.size(px(14.)).text_color(c.on_accent))),
        )
}

/// Adds people to a group.
pub struct AddPeople {
    chats: Entity<Chats>,
    chat: Uuid,
    chosen: Vec<Address>,
}

impl AddPeople {
    pub fn ask(chat: Uuid, window: &mut Window, cx: &mut App) {
        let chats = Chats::of(cx);
        let view = Self { chats, chat, chosen: Vec::new() };
        open_dialog("Add people", px(440.), |_, cx| cx.new(|_| view), window, cx);
    }
}

impl Render for AddPeople {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let view = self.chats.read(cx).view().clone();
        let me = self.chats.read(cx).me();
        let chat = view.chat(self.chat);
        let others = view.contacts.iter().filter(|contact| {
            // The hub that keeps the chat has to know them.
            let homes = chat.map(|chat| chat.keeper).into_iter().chain(me.map(|me| me.home));
            let can_come = chat.is_some_and(|chat| me.is_some_and(|me| chat.keeper == me.home))
                || homes.into_iter().any(|home| home == contact.address.home);
            !contact.is_ai() && can_come && chat.is_none_or(|chat| chat.member(contact.address).is_none())
        });
        let people =
            to_choose(others, me, &self.chosen, cx, |this: &mut Self, who, _, _| toggle(&mut this.chosen, who));
        let words = match people.is_empty() {
            true => "Everyone is already in this chat.",
            false => "New members can't see earlier messages.",
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(div().flex().flex_col().gap(px(2.)).children(people));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("add", "Add").primary().needs(self.chosen.is_empty().then_some("Select someone")).on_click(
                cx.listener(|this, _, window, cx| {
                    let chosen = std::mem::take(&mut this.chosen);
                    this.chats.read(cx).change(this.chat, Wish::Add(chosen));
                    close_dialog(window, cx);
                }),
            ),
            Button::cancel("cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

/// Changes the name and the picture of a group.
pub struct Describe {
    chats: Entity<Chats>,
    chat: Arc<ChatView>,
    /// What it was called.
    title: String,
    name: Entity<InputState>,
    emblem: Entity<EmblemChoice>,
    _changes: [Subscription; 2],
}

impl Describe {
    /// `title` is empty if nobody has given it a name.
    pub fn ask(chat: Arc<ChatView>, title: String, window: &mut Window, cx: &mut App) {
        let make = move |window: &mut Window, cx: &mut Context<Self>| {
            let chats = Chats::of(cx);
            let before = title.clone();
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("(No name)").default_value(before));
            let emblem = cx.new(|cx| {
                let mut emblem = EmblemChoice::of(chat.id, &chat.emblem);
                emblem.set_name(name.read(cx).value().trim(), cx);
                emblem
            });
            let changes = [
                cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.save(window, cx),
                        InputEvent::Change => {
                            let name = this.name.read(cx).value();
                            this.emblem.update(cx, |emblem, cx| emblem.set_name(name.trim(), cx));
                        }
                        _ => {}
                    }
                    cx.notify();
                }),
                cx.observe(&emblem, |_, _, cx| cx.notify()),
            ];
            Self { chats, chat, title, name, emblem, _changes: changes }
        };
        let make = |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx| make(window, cx));
            let focus = view.read(cx).name.focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_dialog("Name and picture", px(500.), make, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Only what is different, because somebody else may be changing the rest.
        let title = self.name.read(cx).value().trim().to_owned();
        if title != self.title {
            self.chats.read(cx).change(self.chat.id, hub_client::messenger::Wish::Rename(title));
        }
        save_emblem(&self.emblem, self.chat.id, &self.chats, cx);
        close_dialog(window, cx);
    }
}

impl Render for Describe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, name) = (self.name.read(cx).value(), Field::new(&self.name, "Group name"));
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(choose_emblem(&self.emblem, &title, names_in(&self.chat), name, cx))
            .child(dialog_buttons(
                Button::new("save", "Save")
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::cancel("cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}

/// The number two people compare to be sure that nobody sits between them.
pub struct SafetyNumber {
    name: SharedString,
    number: SharedString,
}

impl SafetyNumber {
    pub fn show(name: &str, number: String, window: &mut Window, cx: &mut App) {
        let view = Self { name: first_name(name).to_owned().into(), number: number.into() };
        open_dialog("Verify safety number", px(460.), |_, cx| cx.new(|_| view), window, cx);
    }
}

impl Render for SafetyNumber {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let parts: Vec<&str> = self.number.split_whitespace().collect();
        let lines = parts.chunks(4).map(|line| {
            div()
                .flex()
                .justify_center()
                .gap(px(22.))
                .children(line.iter().map(|part| div().w(px(70.)).text_center().child((*part).to_owned())))
        });
        let name = &self.name;
        let words = format!(
            "Compare this number with the one {name} sees for you, in person or on a call. If they match, your chat \
             is secure and nobody else can read it, even if the hub is compromised."
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&style).text_color(c.text_secondary).child(words))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .py(px(20.))
                    .rounded(px(18.))
                    .bg(c.selected)
                    .border_1()
                    .border_color(c.selected_border)
                    .font_family(style.mono_font.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_as_large_as(pt(18.))
                    .children(lines.collect::<Vec<_>>()),
            )
            .child(dialog_buttons(
                Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx)),
                div(),
                None,
                cx,
            ))
    }
}
