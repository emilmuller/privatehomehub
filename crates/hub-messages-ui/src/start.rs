//! Starting a chat or a meeting, and adding people to a chat.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, Focusable, FontWeight, Role, SharedString, Subscription, Toggled,
    Window, div, px,
};
use hub_app::HomeAssistant;
use hub_client::{
    messenger::{Address, ChatView, HomeAi, HomeView, Wish},
    protocol::{HubKey, chats::Contact},
};
use hub_ui::{
    ActiveStyle, Asked, AssistantIcon, Avatar, Button, Field, Icon, Kind, StyledText, close_dialog, dialog_buttons,
    dialog_content, on_off, open_dialog, pt, switch,
};
use uuid::Uuid;

use crate::{
    assistants,
    chats::Chats,
    emblem::{EmblemChoice, choose_emblem, save_emblem},
    faces::names_in,
    rows::first_name,
};

/// What the AI does in a chat, in words everybody understands.
pub const WITH_AI: &str = "It can read this chat on your hub, replies when it can help, and remembers what's worth keeping \
     for the people in it. Everyone can see and delete what it remembers.";
pub const WITHOUT_AI: &str = "Only the people in the chat can read the messages.";

const MEETING: &str = "Meeting";

pub struct NewChat {
    chats: Entity<Chats>,
    chosen: Vec<Address>,
    name: Entity<InputState>,
    emblem: Entity<EmblemChoice>,
    /// What was chosen about the AI of each home. Before that it depends on who is in the chat, see
    /// [`NewChat::with_ai`].
    with_ai: HashMap<HubKey, bool>,
    /// The chat is there, and opens in the window that asked.
    started: Option<Started>,
    _changes: [Subscription; 3],
}

type Started = Box<dyn FnOnce(Uuid, &mut App)>;

impl NewChat {
    /// Asks who to talk to. `chosen` are the ones already picked.
    pub fn ask(
        chosen: Vec<Address>,
        started: impl FnOnce(Uuid, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let make = |window: &mut Window, cx: &mut Context<Self>| {
            let chats = Chats::of(cx);
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("Such as Weekend or Homework"));
            let emblem = cx.new(|_| EmblemChoice::default());
            let changes = [
                cx.observe(&chats, |_, _, cx| cx.notify()),
                cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.start(window, cx);
                    }
                    cx.notify();
                }),
                cx.observe(&emblem, |_, _, cx| cx.notify()),
            ];
            Self {
                chats,
                chosen,
                name,
                emblem,
                with_ai: HashMap::new(),
                started: Some(Box::new(started)),
                _changes: changes,
            }
        };
        open_dialog("New chat", px(500.), |window, cx| cx.new(|cx| make(window, cx)), window, cx);
    }

    /// The AI takes part from the beginning if everybody lives here. People of other homes did not choose it, and it runs
    /// on a computer that is not theirs, so somebody has to want it there.
    fn with_ai(&self, home: HubKey, cx: &App) -> bool {
        let mine = self.chats.read(cx).me().map(|me| me.home);
        let is_at_home = || Some(home) == mine && self.chosen.iter().all(|who| Some(who.home) == mine);
        self.with_ai.get(&home).copied().unwrap_or_else(is_at_home)
    }

    /// The homes of everybody who will be in the chat, this one first.
    fn homes(&self, contacts: &[Contact], cx: &App) -> Vec<HomeView> {
        let Some(me) = self.chats.read(cx).me() else { return Vec::new() };
        let mut homes: Vec<HomeView> = Vec::new();
        for who in std::iter::once(&me).chain(&self.chosen) {
            let contact = contacts.iter().find(|contact| contact.address == *who);
            if let Some(contact) = contact.filter(|_| homes.iter().all(|home| home.key != who.home)) {
                let (name, is_mine) = (contact.home.clone(), who.home == me.home);
                homes.push(HomeView { key: who.home, name, is_mine, ai: HomeAi::Not });
            }
        }
        homes
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chosen.is_empty() {
            return;
        }
        let is_group = self.chosen.len() > 1;
        let (title, emoji) = match is_group {
            true => (self.name.read(cx).value().trim().to_owned(), self.emblem.read(cx).as_emoji().to_owned()),
            false => Default::default(),
        };
        // Those of other homes are asked. The one of this home is there from the beginning.
        let homes = self.homes(&self.chats.read(cx).view().contacts, cx);
        let (mine, others): (Vec<_>, Vec<_>) =
            homes.into_iter().filter(|home| self.with_ai(home.key, cx)).partition(|home| home.is_mine);
        let started = self.chats.update(cx, |chats, cx| {
            let chat = chats.start(&self.chosen, &title, &emoji, !mine.is_empty(), cx)?;
            for home in &others {
                chats.change(chat, Wish::Ai { home: home.key, on: true });
            }
            Some(chat)
        });
        if let Some(chat) = started {
            if is_group && emoji.is_empty() {
                save_emblem(&self.emblem, chat, &self.chats, cx);
            }
            close_dialog(window, cx);
            if let Some(started) = self.started.take() {
                cx.defer(move |cx| started(chat, cx));
            }
        }
    }
}

impl NewChat {
    fn assistants(&self, contacts: &[Contact], cx: &Context<Self>) -> Option<AnyElement> {
        let homes = self.homes(contacts, cx);
        if let [home] = homes.as_slice() {
            let key = home.key;
            let choice = ai_switch(self.with_ai(key, cx), cx, move |this: &mut Self, on, cx| {
                this.with_ai.insert(key, on);
                cx.notify();
            });
            return Some(choice.into_any_element());
        }
        let rows = homes.iter().enumerate().map(|(index, home)| {
            let (key, on) = (home.key, self.with_ai(home.key, cx));
            let words = match (home.is_mine, on) {
                (true, true) => "Can read this chat from the start".to_owned(),
                (false, true) if homes.len() > 2 => "Joins when every other home allows it".to_owned(),
                (false, true) => format!("Joins when {} allows it", home.name),
                (_, false) => "Not in this chat".to_owned(),
            };
            let name = if home.is_mine { HomeAssistant::name(cx) } else { "Assistant".into() };
            let whose = (!home.is_mine).then_some(home.name.as_str());
            let include = format!("Include {}", assistants::called(&name, whose));
            let this = cx.weak_entity();
            let choice = on_off(("assistant-of", index), include, on, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.with_ai.insert(key, on);
                    cx.notify();
                });
            });
            assistants::row(index, &name, home, on, &words, cx).child(choice)
        });
        (!homes.is_empty()).then(|| assistants::card(rows.collect(), assistants::BETWEEN_HOMES, cx))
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
        let people = to_choose(others, me, &self.chosen, cx, |this: &mut Self| &mut this.chosen);
        let is_group = self.chosen.len() > 1;
        let group = is_group.then(|| {
            let contact = |who: &Address| contacts.iter().find(|contact| contact.address == *who);
            let people = self.chosen.iter().filter_map(contact);
            let people = people.map(|contact| (contact.name.clone(), contact.person)).collect::<Vec<_>>();
            let names = people.iter().map(|(name, _)| first_name(name)).collect::<Vec<_>>().join(", ");
            let title = Some(self.name.read(cx).value().trim().to_owned()).filter(|title| !title.is_empty());
            let name = Field::new(&self.name, "Group name");
            choose_emblem(&self.emblem, &title.unwrap_or(names), people, name, cx)
        });
        let label = match self.chosen.as_slice() {
            [one] => {
                let name = contacts.iter().find(|contact| contact.address == *one).map(|contact| contact.name.clone());
                format!("Message {}", first_name(&name.unwrap_or_default()))
            }
            [] => "Start chat".into(),
            _ => "Create group".into(),
        };
        let nobody = people.is_empty();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .when(!nobody, |this| {
                let note = "Select one person, or several to create a group.";
                this.child(div().text_body(&style).text_color(c.text_secondary).child(note))
            })
            .child(div().flex().flex_col().gap(px(2.)).children(people))
            .when(nobody, |this| {
                this.child(
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .child("There's no one else at home yet. Invite people under People."),
                )
            })
            .children(group)
            .when(has_ai && !nobody, |this| this.children(self.assistants(&contacts, cx)));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("start", label)
                .primary()
                .disabled(self.chosen.is_empty())
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            Button::new("cancel", "Cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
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
        let started = self.chats.update(cx, |chats, cx| chats.start_group(&self.chosen, &name, "🎥", cx));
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
        let people = to_choose(others, me, &self.chosen, cx, |this: &mut Self| &mut this.chosen);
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
                .icon(Icon::Named("video-call"))
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            Button::new("cancel", "Cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

/// Lets the AI into a chat or sends it away, with what that means.
pub fn ai_switch<V: 'static, F: Fn(&mut V, bool, &mut Context<V>) + 'static>(
    on: bool,
    cx: &Context<V>,
    change: F,
) -> impl IntoElement + use<V, F> {
    let style = cx.style();
    let c = &style.colors;
    let this = cx.weak_entity();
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
                .child(div().text_caption(&style).child(if on { WITH_AI } else { WITHOUT_AI })),
        )
}

fn toggle(chosen: &mut Vec<Address>, who: Address) {
    match chosen.iter().position(|other| *other == who) {
        Some(place) => drop(chosen.remove(place)),
        None => chosen.push(who),
    }
}

/// People to pick, first those at home and then those of each other home, under its name.
fn to_choose<'a, V: 'static>(
    people: impl Iterator<Item = &'a Contact>,
    me: Option<Address>,
    chosen: &[Address],
    cx: &Context<V>,
    of: impl Fn(&mut V) -> &mut Vec<Address> + Copy + 'static,
) -> Vec<AnyElement> {
    let style = cx.style();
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
            let name = div()
                .px(px(12.))
                .pt(px(if index == 0 { 0. } else { 12. }))
                .pb(px(2.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_caption(&style)
                .text_color(style.colors.text_tertiary)
                .child(Icon::Home.size(px(14.)).text_color(style.colors.text_tertiary))
                .child(div().min_w_0().truncate().child(name.to_owned()));
            rows.push(name.into_any_element());
        }
        rows.extend(people.into_iter().map(|contact| {
            let who = contact.address;
            let toggle = cx.listener(move |this: &mut V, _: &gpui_kit::ClickEvent, _, cx| {
                toggle(of(this), who);
                cx.notify();
            });
            person(contact, chosen.contains(&who), cx).on_click(toggle).into_any_element()
        }));
    }
    rows
}

/// Somebody to pick.
fn person(contact: &Contact, is_chosen: bool, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    let style = cx.style();
    let c = &style.colors;
    let can_read = contact.identity.is_some();
    div()
        .id(ElementId::Uuid(contact.address.mark()))
        .role(Role::CheckBox)
        .aria_label(contact.name.clone())
        .aria_toggled(if is_chosen { Toggled::True } else { Toggled::False })
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(16.))
        .when(is_chosen, |this| this.bg(c.selected))
        .when(!is_chosen && can_read, |this| this.hover(|this| this.bg(c.subtle_hover)))
        .when(!can_read, |this| this.opacity(0.5))
        .child(Avatar::new(contact.name.clone()).of(contact.person).size(px(40.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).truncate().child(contact.name.clone()))
                .when(!can_read, |this| this.child(div().text_caption(&style).child("Hasn't opened the app yet"))),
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
        let people = to_choose(others, me, &self.chosen, cx, |this: &mut Self| &mut this.chosen);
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
            Button::new("add", "Add").primary().disabled(self.chosen.is_empty()).on_click(cx.listener(
                |this, _, window, cx| {
                    let chosen = std::mem::take(&mut this.chosen);
                    this.chats.read(cx).change(this.chat, Wish::Add(chosen));
                    close_dialog(window, cx);
                },
            )),
            Button::new("cancel", "Cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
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
            let emblem = cx.new(|_| EmblemChoice::of(chat.id, &chat.emblem));
            let changes = [
                cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save(window, cx);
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
                Button::new("cancel", "Cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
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
