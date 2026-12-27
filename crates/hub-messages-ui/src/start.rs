//! Starting a chat or a meeting, and adding people to a chat. Groups are in `group`.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, ClickEvent, Context, ElementId, Entity, Focusable, FontWeight, SharedString,
    Subscription, Window, div, px,
};
use hub_app::{HomeAssistant, invite, model_of_home};
use hub_client::{
    messenger::{Address, ChatView, Wish},
    protocol::{HubKey, ai::AiUse, chats::Contact},
};
use hub_ui::{
    ActiveStyle, Asked, Avatar, Button, FORM_PICTURE, Field, FormGroup, FormOption, Icon, Link, StyledText,
    close_dialog, dialog_buttons, dialog_content, form_block, form_item, form_row, intro, on_off, open_dialog, pt,
    smooth,
};
use hub_views::{
    chat::{
        about_assistant, assistants_to_choose, first_name, homes_of, is_there_from_the_start, names_in, other_homes,
    },
    models::picker::about_new_chat,
};
use uuid::Uuid;

use crate::{
    assistants::{self, Model},
    calls,
    chats::Chats,
    emblem::{EmblemChoice, choose_emblem, save_emblem},
    group::new_group,
};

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

    pub fn is_wanted(&self, home: HubKey, me: Address, others: &[Address]) -> bool {
        self.chosen.get(&home).copied().unwrap_or_else(|| is_there_from_the_start(home, me, others))
    }

    /// Asks the other homes for their AIs that somebody wants in a new chat. The one of this home is there already.
    pub fn ask_for_others(&self, chat: Uuid, me: Address, others: &[Address], chats: &Chats) {
        for home in other_homes(me, others).into_iter().filter(|home| self.is_wanted(*home, me, others)) {
            chats.change(chat, Wish::Ai { home, on: true });
        }
    }

    /// Starts a chat with one person and these AIs.
    pub fn start(&self, who: Address, chats: &Entity<Chats>, cx: &mut App) -> Option<Uuid> {
        chats.update(cx, |chats, cx| {
            let me = chats.me()?;
            let chat = chats.start(who, self.is_wanted(me.home, me, &[who]), cx)?;
            self.ask_for_others(chat, me, &[who], chats);
            Some(chat)
        })
    }

    /// Asks for the AI of every home with somebody in the chat. `of` finds this in the view that shows it.
    pub fn draw<V: 'static>(
        &self,
        contacts: &[Contact],
        me: Address,
        others: &[Address],
        of: impl Fn(&mut V) -> &mut Self + Copy + 'static,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let homes = homes_of(contacts, me, others);
        let model = model_of_home(AiUse::Messages, cx).and_then(|now| now.model);
        let model = model
            .filter(|_| self.is_wanted(me.home, me, others))
            .map(|model| about_new_chat(&model, if homes.len() < 2 { "It" } else { "Your assistant" }));
        if homes.len() < 2 {
            let choose = move |this: &mut V, on, cx: &mut Context<V>| {
                of(this).chosen.insert(me.home, on);
                cx.notify();
            };
            let is_wanted = self.is_wanted(me.home, me, others);
            return ai_switch(is_wanted, self.of_a_group, Model::named(model), cx, choose).into_any_element();
        }
        let all = assistants_to_choose(&homes, &HomeAssistant::name(cx), |home| self.is_wanted(home, me, others));
        let rows = all.into_iter().enumerate().map(|(index, assistant)| {
            let (home, on) = (assistant.home, assistant.is_included);
            let this = cx.weak_entity();
            let choice = on_off(("assistant-of", index), assistant.include.clone(), on, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    of(this).chosen.insert(home, on);
                    cx.notify();
                });
            });
            assistants::row(index, &assistant, cx).child(choice).into_any_element()
        });
        assistants::card(rows.collect(), model.as_deref())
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
    /// Asks who to talk to. Whoever knows that already uses [`WhichAis::start`], so that nobody chooses somebody twice.
    pub fn ask(started: impl Fn(Uuid, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
        let from = window.window_handle();
        let make = move |_: &mut Window, cx: &mut Context<Self>| {
            let chats = Chats::of(cx);
            let _changes = cx.observe(&chats, |_, _, cx| cx.notify());
            Self { chats, chosen: None, with_ai: WhichAis::default(), from, started: Rc::new(started), _changes }
        };
        open_dialog("New chat", px(460.), |window, cx| cx.new(|cx| make(window, cx)), window, cx);
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let started = self.chosen.and_then(|who| self.with_ai.start(who, &self.chats, cx));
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
        let chats = self.chats.read(cx);
        let me = chats.me();
        let contacts = chats.view().contacts.clone();
        let has_ai = contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some());
        let others = contacts.iter().filter(|contact| !contact.is_ai() && Some(contact.address) != me);
        let pick = |this: &mut Self, who: Address, _: &mut Window, _: &mut Context<Self>| {
            this.chosen = (this.chosen != Some(who)).then_some(who);
        };
        let mut people = to_choose(others, me, self.chosen.as_slice(), HowMany::One, cx, pick);
        if people.is_empty() {
            people.push(nobody_else(cx));
        }
        let label = match self.chosen {
            Some(one) => {
                let name = contacts.iter().find(|contact| contact.address == one).map(|contact| contact.name.clone());
                format!("Message {}", first_name(&name.unwrap_or_default()))
            }
            None => "Start chat".into(),
        };
        let sign = Icon::Named("group").size(px(16.)).text_color(style.colors.accent_text);
        let sign = div().flex().items_center().justify_center().size(FORM_PICTURE).rounded_full().child(sign);
        let group = FormOption::new("new-group", "New group")
            .picture(sign.bg(style.colors.selected))
            .text("With its own chat, files, photos and calendars")
            .on_click(cx.listener(|this, _, window, cx| this.to_group(window, cx)));
        let ais = me.filter(|_| has_ai && self.chosen.is_some());
        let ais = ais.map(|me| {
            self.with_ai.draw(&contacts, me, self.chosen.as_slice(), |this: &mut Self| &mut this.with_ai, cx)
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(FormGroup::new().child(group))
            .children(people)
            .child(smooth("ais").in_gap(px(18.)).children(ais));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("start", label)
                .primary()
                .needs(self.chosen.is_none().then_some("Select someone"))
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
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
        cx.defer(move |cx| calls::meet(chat, true, cx));
    }
}

impl Render for NewMeeting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chats = self.chats.read(cx);
        let me = chats.me();
        let contacts = chats.view().contacts.clone();
        let others = contacts.iter().filter(|contact| !contact.is_ai() && Some(contact.address) != me);
        let pick = |this: &mut Self, who, _: &mut Window, _: &mut Context<Self>| toggle(&mut this.chosen, who);
        let mut people = to_choose(others, me, &self.chosen, HowMany::Several, cx, pick);
        let last = people.pop().unwrap_or_else(|| nobody_else(cx));
        let words = "Copy the meeting link during the call to invite anyone else. They join from a browser, without \
                     an account, once you admit them.";
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(FormGroup::new().child(Field::new(&self.name, "Name")))
            .children(people)
            .child(last.note(words));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("start", "Start meeting")
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

/// Lets the AI into a chat or sends it away, with what that means and which model it uses.
pub fn ai_switch<V: 'static, F: Fn(&mut V, bool, &mut Context<V>) + 'static>(
    on: bool,
    of_a_group: bool,
    model: Model,
    cx: &Context<V>,
    change: F,
) -> impl IntoElement + use<V, F> {
    let this = cx.weak_entity();
    let words = [about_assistant(on, of_a_group).to_owned()].into_iter().chain(model.about);
    let words = words.collect::<Vec<_>>().join("\n\n");
    let name = format!("Include {}", HomeAssistant::called(cx));
    let face = assistants::ai_face(0, None, FORM_PICTURE, Default::default(), cx);
    let face = div().flex_none().when(!on, |this| this.opacity(0.45)).child(face);
    let choice = on_off("with-ai", name.clone(), on, cx, move |on, _, cx| {
        let _ = this.update(cx, |this, cx| change(this, on, cx));
    });
    FormGroup::new().child(form_item(face, name, "", cx).child(choice)).children(model.row).note(words)
}

pub fn toggle<T: PartialEq>(chosen: &mut Vec<T>, one: T) {
    match chosen.iter().position(|other| *other == one) {
        Some(place) => drop(chosen.remove(place)),
        None => chosen.push(one),
    }
}

/// How many of the people in a list can be picked.
#[derive(Clone, Copy, PartialEq)]
pub enum HowMany {
    One,
    Several,
}

/// People to pick, first those at home and then those of each other home, under its name.
pub fn to_choose<'a, V: 'static>(
    people: impl Iterator<Item = &'a Contact>,
    me: Option<Address>,
    chosen: &[Address],
    how_many: HowMany,
    cx: &Context<V>,
    pick: impl Fn(&mut V, Address, &mut Window, &mut Context<V>) + Copy + 'static,
) -> Vec<FormGroup> {
    let mut homes: Vec<(HubKey, &str, Vec<&Contact>)> = Vec::new();
    for contact in people {
        match homes.iter_mut().find(|(home, ..)| *home == contact.address.home) {
            Some((.., people)) => people.push(contact),
            None => homes.push((contact.address.home, &contact.home, vec![contact])),
        }
    }
    homes.sort_by_key(|(home, name, _)| (me.is_none_or(|me| me.home != *home), name.to_lowercase()));
    let only_here = homes.iter().all(|(home, ..)| me.is_some_and(|me| me.home == *home));
    let of_home = |(_, name, people): (HubKey, &str, Vec<&Contact>)| {
        let rows = people.into_iter().map(|contact| {
            let who = contact.address;
            let note = contact.identity.is_none().then_some(NOT_YET);
            let row = person(who.mark(), &contact.name, contact.person, note, chosen.contains(&who), how_many);
            row.on_click(cx.listener(move |this: &mut V, _: &ClickEvent, window, cx| {
                pick(this, who, window, cx);
                cx.notify();
            }))
        });
        let group = FormGroup::new().children(rows);
        if only_here { group } else { group.title(name.to_owned()) }
    };
    homes.into_iter().map(of_home).collect()
}

pub const NOT_YET: &str = "Hasn't opened the app yet";

/// Somebody to pick, with a few words under the name of who isn't there yet.
pub fn person(
    id: Uuid,
    name: &str,
    person: Option<Uuid>,
    not_yet: Option<&str>,
    is_chosen: bool,
    how_many: HowMany,
) -> FormOption {
    let row = FormOption::new(ElementId::Uuid(id), name.to_owned())
        .picture(Avatar::new(name.to_owned()).of(person).size(FORM_PICTURE))
        .faint(not_yet.is_some())
        .text(not_yet.unwrap_or_default().to_owned());
    match how_many {
        HowMany::One => row.chosen(is_chosen),
        HowMany::Several => row.ticked(is_chosen),
    }
}

/// Instead of a list of people in a home with only one.
pub fn nobody_else(cx: &App) -> FormGroup {
    let link = Link::new("invite", "Invite someone", |_, _, cx| invite(cx));
    FormGroup::new().child(form_row("There's no one else at home yet.", link, cx))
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
        let pick = |this: &mut Self, who, _: &mut Window, _: &mut Context<Self>| toggle(&mut this.chosen, who);
        let mut people = to_choose(others, me, &self.chosen, HowMany::Several, cx, pick);
        let last = people.pop().map(|last| last.note("New members can't see earlier messages.").into_any_element());
        let last =
            last.unwrap_or_else(|| intro("Everyone you can message is already in this chat.", cx).into_any_element());
        let content = div().flex().flex_col().gap(px(18.)).children(people).child(last);
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("add", "Add").primary().needs(self.chosen.is_empty().then_some("Select someone")).on_click(
                cx.listener(|this, _, window, cx| {
                    let chosen = std::mem::take(&mut this.chosen);
                    this.chats.read(cx).change(this.chat, Wish::Add(chosen));
                    close_dialog(window, cx);
                }),
            ),
            Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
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
                Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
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
            .child(intro(words, cx))
            .child(
                FormGroup::new().child(
                    form_block()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .py(px(18.))
                        .font_family(style.mono_font.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .text_as_large_as(pt(16.))
                        .children(lines.collect::<Vec<_>>()),
                ),
            )
            .child(dialog_buttons(
                Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx)),
                div(),
                None,
                cx,
            ))
    }
}
