//! Starting a chat, and adding people to one.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Role,
    SharedString, Subscription, Toggled, Window, div, px,
};
use hub_client::protocol::chats::Contact;
use hub_ui::{
    ActiveStyle, Avatar, Button, Field, Icon, Kind, Light, StyledText, close_dialog, dialog_buttons, dialog_content,
    flyout, open_dialog, switch,
};
use uuid::Uuid;

use crate::{
    chats::Chats,
    emoji::{EmojiPicker, PickedEmoji},
    faces::emblem,
    rows::first_name,
};

/// What the AI does in a chat, in words everybody understands.
pub const WITH_AI: &str =
    "It reads along on your hub, answers when it can help, and stays quiet otherwise. Everybody sees that it is there.";
pub const WITHOUT_AI: &str = "Nobody but the people in the chat can read it, not even the hub.";

pub struct NewChat {
    chats: Entity<Chats>,
    chosen: Vec<Uuid>,
    name: Entity<InputState>,
    emoji: SharedString,
    picker: Entity<EmojiPicker>,
    with_ai: bool,
    _changes: [Subscription; 3],
}

/// The chat is there. It opens.
pub struct Started(pub Uuid);

impl EventEmitter<Started> for NewChat {}

const EMBLEMS: [&str; 10] = ["🏡", "🎉", "⚽", "🍕", "🌻", "✈️", "🎮", "📚", "🎂", "💡"];

impl NewChat {
    /// Asks who to talk to. `chosen` are the ones already picked.
    pub fn ask(chosen: Vec<Uuid>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let view = cx.new(|cx| {
            let chats = Chats::of(cx);
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("Such as Weekend or Homework"));
            let picker = cx.new(|cx| EmojiPicker::new(window, cx));
            let changes = [
                cx.observe(&chats, |_, _, cx| cx.notify()),
                cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.start(window, cx);
                    }
                    cx.notify();
                }),
                cx.subscribe(&picker, |this: &mut Self, _, PickedEmoji(emoji), cx| {
                    this.emoji = (*emoji).into();
                    cx.notify();
                }),
            ];
            // A different one each time makes groups easy to tell apart.
            let emoji = EMBLEMS[Uuid::now_v7().as_bytes()[15] as usize % EMBLEMS.len()].into();
            Self { chats, chosen, name, emoji, picker, with_ai: true, _changes: changes }
        });
        open_dialog("New chat", px(480.), view.clone(), None, window, cx);
        view
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chosen.is_empty() {
            return;
        }
        let is_group = self.chosen.len() > 1;
        let (title, emoji) = match is_group {
            true => (self.name.read(cx).value().trim().to_owned(), self.emoji.to_string()),
            false => Default::default(),
        };
        if let Some(chat) = self.chats.read(cx).start(&self.chosen, &title, &emoji, self.with_ai) {
            close_dialog(window, cx);
            cx.emit(Started(chat));
        }
    }
}

impl Render for NewChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let chats = self.chats.read(cx);
        let me = chats.me().map(|me| me.account);
        let contacts = chats.view().contacts.clone();
        let has_ai = contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some());
        let people: Vec<AnyElement> = contacts
            .iter()
            .filter(|contact| !contact.is_ai() && Some(contact.account) != me)
            .map(|contact| {
                let account = contact.account;
                let toggle = cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
                    toggle(&mut this.chosen, account);
                    cx.notify();
                });
                person(contact, self.chosen.contains(&account), cx).on_click(toggle).into_any_element()
            })
            .collect();
        let is_group = self.chosen.len() > 1;
        let picker = self.picker.clone();
        let group = is_group.then(|| {
            div()
                .flex()
                .items_end()
                .gap(px(12.))
                .child(flyout(
                    "emblem",
                    Button::new("emblem-button", self.emoji.clone()).large(),
                    Anchor::TopLeft,
                    move |_, _| picker.clone(),
                    cx,
                ))
                .child(div().flex_1().child(Field::new(&self.name, "What is the group called?")))
        });
        let label = match self.chosen.as_slice() {
            [one] => {
                let name = contacts.iter().find(|contact| contact.account == *one).map(|contact| contact.name.clone());
                format!("Write to {}", first_name(&name.unwrap_or_default()))
            }
            [] => "Write".into(),
            _ => "Start the group".into(),
        };
        let nobody = people.is_empty();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().flex().flex_col().gap(px(2.)).children(people))
            .when(nobody, |this| {
                this.child(
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .child("There is nobody else at home yet. Invite somebody under People."),
                )
            })
            .children(group)
            .when(has_ai && !nobody, |this| {
                this.child(ai_switch(self.with_ai, cx, |this: &mut Self, on, cx| {
                    this.with_ai = on;
                    cx.notify();
                }))
            });
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window)).child(dialog_buttons(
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
        .child(div().pt(px(3.)).opacity(if on { 1. } else { 0.4 }).child(Light::new("ai-switch-light", px(24.))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(switch("with-ai", "The AI takes part", on, cx, move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| change(this, on, cx));
                }))
                .child(div().text_caption(&style).child(if on { WITH_AI } else { WITHOUT_AI })),
        )
}

fn toggle(chosen: &mut Vec<Uuid>, account: Uuid) {
    match chosen.iter().position(|other| *other == account) {
        Some(place) => drop(chosen.remove(place)),
        None => chosen.push(account),
    }
}

/// Somebody to pick.
fn person(contact: &Contact, is_chosen: bool, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    let style = cx.style();
    let c = &style.colors;
    let can_read = contact.identity.is_some();
    div()
        .id(ElementId::Uuid(contact.account))
        .role(Role::CheckBox)
        .aria_label(contact.name.clone())
        .aria_toggled(if is_chosen { Toggled::True } else { Toggled::False })
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(16.))
        .when(is_chosen, |this| this.bg(c.glow_along()))
        .when(!is_chosen && can_read, |this| this.hover(|this| this.bg(c.subtle_hover)))
        .when(can_read, |this| this.cursor_pointer())
        .when(!can_read, |this| this.opacity(0.5))
        .child(Avatar::new(contact.name.clone()).size(px(40.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).truncate().child(contact.name.clone()))
                .when(!can_read, |this| this.child(div().text_caption(&style).child("Has not opened the app yet"))),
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
                .when(is_chosen, |this| this.bg(c.lamp()).child(Icon::Check.size(px(14.)).text_color(c.on_accent))),
        )
}

/// Adds people to a group.
pub struct AddPeople {
    chats: Entity<Chats>,
    chat: Uuid,
    chosen: Vec<Uuid>,
}

impl AddPeople {
    pub fn ask(chat: Uuid, window: &mut Window, cx: &mut App) {
        let chats = Chats::of(cx);
        let view = cx.new(|_| Self { chats, chat, chosen: Vec::new() });
        open_dialog("Add people", px(440.), view, None, window, cx);
    }
}

impl Render for AddPeople {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let view = self.chats.read(cx).view().clone();
        let inside: Vec<Uuid> = view
            .chat(self.chat)
            .map_or_else(Vec::new, |chat| chat.members.iter().map(|member| member.address.account).collect());
        let people = view.contacts.iter().filter(|contact| !contact.is_ai() && !inside.contains(&contact.account));
        let people: Vec<AnyElement> = people
            .map(|contact| {
                let account = contact.account;
                let toggle = cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
                    toggle(&mut this.chosen, account);
                    cx.notify();
                });
                person(contact, self.chosen.contains(&account), cx).on_click(toggle).into_any_element()
            })
            .collect();
        let words = match people.is_empty() {
            true => "Everybody at home is in this chat already.",
            false => "They see what is written from now on, not what was said before.",
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(div().flex().flex_col().gap(px(2.)).children(people));
        div().flex().flex_col().gap(px(18.)).child(dialog_content(content, window)).child(dialog_buttons(
            Button::new("add", "Add").primary().disabled(self.chosen.is_empty()).on_click(cx.listener(
                |this, _, window, cx| {
                    let chosen = std::mem::take(&mut this.chosen);
                    this.chats.read(cx).change(this.chat, hub_client::messenger::Wish::Add(chosen));
                    close_dialog(window, cx);
                },
            )),
            Button::new("cancel", "Cancel").kind(Kind::Subtle).on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

/// Changes the name and the emblem of a group.
pub struct Describe {
    chats: Entity<Chats>,
    chat: Uuid,
    name: Entity<InputState>,
    emoji: SharedString,
    picker: Entity<EmojiPicker>,
    _changes: [Subscription; 2],
}

impl Describe {
    pub fn ask(chat: Uuid, title: String, emoji: String, window: &mut Window, cx: &mut App) {
        let view = cx.new(|cx| {
            let chats = Chats::of(cx);
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("No name").default_value(title));
            let picker = cx.new(|cx| EmojiPicker::new(window, cx));
            let changes = [
                cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save(window, cx);
                    }
                }),
                cx.subscribe(&picker, |this: &mut Self, _, PickedEmoji(emoji), cx| {
                    this.emoji = (*emoji).into();
                    cx.notify();
                }),
            ];
            Self { chats, chat, name, emoji: emoji.into(), picker, _changes: changes }
        });
        let focus: FocusHandle = view.read(cx).name.focus_handle(cx);
        open_dialog("Name and picture", px(440.), view, Some(focus), window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.name.read(cx).value().trim().to_owned();
        let wish = hub_client::messenger::Wish::Describe { title, emoji: self.emoji.to_string() };
        self.chats.read(cx).change(self.chat, wish);
        close_dialog(window, cx);
    }
}

impl Render for Describe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.name.read(cx).value();
        let picker = self.picker.clone();
        let emoji = if self.emoji.is_empty() { "💬".into() } else { self.emoji.clone() };
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().flex().justify_center().child(emblem(&emoji, &title, px(92.))))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(12.))
                    .child(flyout(
                        "emblem",
                        Button::new("emblem-button", emoji).large(),
                        Anchor::TopLeft,
                        move |_, _| picker.clone(),
                        cx,
                    ))
                    .child(div().flex_1().child(Field::new(&self.name, "What is it called?"))),
            )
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
        let view = cx.new(|_| Self { name: first_name(name).to_owned().into(), number: number.into() });
        open_dialog("Check that it is them", px(460.), view, None, window, cx);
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
            "{name} finds the same number under your name. Read it to each other when you meet or on the phone. If it \
             matches, nobody can listen in, not even somebody who took over the hub."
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
                    .bg(c.glow)
                    .border_1()
                    .border_color(c.glow_border)
                    .font_family(style.mono_font.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(18.))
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

/// Asks before something that others notice.
pub struct Sure {
    words: SharedString,
    yes: SharedString,
    no: SharedString,
    act: Rc<dyn Fn(&mut App)>,
}

impl Sure {
    pub fn ask(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: &'static str,
        no: &'static str,
        act: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let sure = Self { words: words.into(), yes: yes.into(), no: no.into(), act: Rc::new(act) };
        let sure = cx.new(|_| sure);
        open_dialog(title, px(440.), sure, None, window, cx);
    }
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let act = self.act.clone();
        div().flex().flex_col().gap(px(18.)).child(div().text_body(&cx.style()).child(self.words.clone())).child(
            dialog_buttons(
                Button::new("yes", self.yes.clone()).kind(Kind::Primary).on_click(move |_, window, cx| {
                    close_dialog(window, cx);
                    act(cx);
                }),
                Button::new("no", self.no.clone()).on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ),
        )
    }
}
