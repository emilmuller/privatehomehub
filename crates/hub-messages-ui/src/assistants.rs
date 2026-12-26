//! Draws the assistants in a chat, see [`hub_views::chat`]: who they are, and the buttons to let them in or not.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Pixels, div, linear_color_stop, linear_gradient, px};
use hub_app::HomeAssistant;
use hub_client::{
    messenger::{ChatView, Wish},
    protocol::HubKey,
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, FORM_PICTURE, FormGroup, Kind, Mood, StyledText, colors_of, form_item, glass,
    motion::Appears, on_off,
};
use hub_views::chat::{self, Assistant, BETWEEN_HOMES, Request};
use uuid::Uuid;

use crate::chats::Chats;

/// Whoever starts a chat can have the one of this home there from the beginning.
const LATER: &str = "To add one, every home has to allow it.";

/// The assistant of this home with its picture, or that of another home in a colour that belongs to that one.
///
/// `doing` is what it does, and how many letters of its answer there are.
pub fn ai_face(id: u64, home: Option<&str>, size: Pixels, doing: (Mood, usize), cx: &App) -> AnyElement {
    let (mood, letters) = doing;
    let Some(home) = home else {
        return HomeAssistant::face(("ai-face", id), size, cx).mood(mood).letters(letters).into_any_element();
    };
    let (light, deep) = colors_of(home);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded_full()
        .bg(linear_gradient(
            145.,
            linear_color_stop(light.opacity(0.42), 0.),
            linear_color_stop(deep.opacity(0.42), 1.),
        ))
        .child(AssistantIcon::new(("ai-face", id), size * 0.74).mood(mood).letters(letters))
        .into_any_element()
}

fn want(chat: Uuid, home: HubKey, on: bool, cx: &mut App) {
    Chats::of(cx).read(cx).change(chat, Wish::Ai { home, on });
}

fn allow_and_deny(chat: Uuid, index: usize, home: HubKey) -> Div {
    let allow = Button::new(("allow-assistant", index), "Allow").primary();
    let deny = Button::new(("deny-assistant", index), "Deny").kind(Kind::Subtle);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(allow.on_click(move |_, _, cx| want(chat, home, true, cx)))
        .child(deny.on_click(move |_, _, cx| want(chat, home, false, cx)))
}

/// Which model the assistant of this home uses in a chat.
#[derive(Default)]
pub struct Model {
    /// With the menu to choose another one, for below its assistant.
    pub row: Option<AnyElement>,
    /// Who gets to read the messages for that, who pays and who can change it.
    pub about: Option<String>,
}

impl Model {
    /// For a chat that is about to begin.
    pub fn named(about: Option<String>) -> Self {
        Self { row: None, about }
    }
}

/// A line for the assistant of each home in a chat with several, with what it does there.
pub fn list(chat: &ChatView, mut model: Model, cx: &App) -> AnyElement {
    let id = chat.id;
    let rows = chat::assistants(chat, &HomeAssistant::name(cx)).into_iter().enumerate().map(|(index, assistant)| {
        let home = assistant.home;
        let control = match assistant.asks_me {
            true => allow_and_deny(id, index, home).into_any_element(),
            false => {
                let (name, on) = (assistant.include.clone(), assistant.is_included);
                on_off(("assistant-of", index), name, on, cx, move |on, _, cx| want(id, home, on, cx))
                    .into_any_element()
            }
        };
        let is_ours = assistant.elsewhere.is_none();
        let row = row(index, &assistant, cx).child(control).into_any_element();
        [Some(row), if is_ours { model.row.take() } else { None }]
    });
    let rows = rows.flatten().flatten().collect();
    let more = [Some(LATER.to_owned()), model.about].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    card(rows, Some(&more))
}

/// The assistant of a home, for a list of them.
pub fn row(index: usize, assistant: &Assistant, cx: &App) -> Div {
    let face = ai_face(index as u64, assistant.elsewhere.as_deref(), FORM_PICTURE, Default::default(), cx);
    let face = div().flex_none().when(!assistant.is_included, |this| this.opacity(0.45)).child(face);
    form_item(face, assistant.label.clone(), assistant.words.clone(), cx)
}

/// `more` comes after what is the same everywhere.
pub fn card(rows: Vec<AnyElement>, more: Option<&str>) -> AnyElement {
    let words = [BETWEEN_HOMES].into_iter().chain(more).collect::<Vec<_>>().join(" ");
    FormGroup::new().title("Assistants").children(rows).note(words).into_any_element()
}

/// The assistants that wait for a yes from this home, each with what a yes means.
pub fn requests(chat: &ChatView, cx: &App) -> Vec<AnyElement> {
    let style = cx.style();
    let id = chat.id;
    let card = |(index, request): (usize, Request)| {
        let face = ai_face(1_000 + index as u64, request.elsewhere.as_deref(), px(40.), Default::default(), cx);
        div()
            .relative()
            .w_full()
            .mb(px(10.))
            .rounded(px(22.))
            .child(glass(px(22.)))
            .child(
                div().relative().flex().items_start().gap(px(14.)).p(px(16.)).child(face).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(div().text_strong(&style).child(request.title))
                        .child(div().text_note(&style).child(request.words))
                        .child(div().text_note(&style).child(request.more))
                        .child(allow_and_deny(id, 1_000 + index, request.home).pt(px(8.))),
                ),
            )
            .appears(("assistant-request", index))
            .into_any_element()
    };
    chat::requests(chat, &HomeAssistant::name(cx)).into_iter().enumerate().map(card).collect()
}
