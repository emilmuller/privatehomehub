//! The assistants in a chat. Every home with people in it can have its own there, and all of these homes have to agree.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, FontWeight, Pixels, SharedString, div, linear_color_stop, linear_gradient, px};
use hub_app::HomeAssistant;
use hub_client::{
    messenger::{Address, Body, ChatView, HomeAi, HomeView, MemberRole, Wish},
    protocol::HubKey,
};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Kind, Mood, StyledText, colors_of, glass, motion::Appears, on_off};
use uuid::Uuid;

use crate::{chats::Chats, rows::first_name};

/// What an assistant is until its home gives it a name.
const ASSISTANT: &str = "Assistant";

/// What all of them have in common in a chat with people from several homes.
const BETWEEN_HOMES: &str = "An assistant reads new messages on its home's hub, using the AI service that home has \
     chosen, and replies when it can help. With several homes in a chat, it only knows what's said here, not what's in \
     anyone's calendar, mail or files. Anyone can remove it.";
/// Whoever starts a chat can have the one of this home there from the beginning.
const LATER: &str = "To add one, every home has to allow it.";

/// Whose assistant it is, for whoever looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose<'a> {
    /// Everybody in the chat lives here, so there is no other.
    Ours,
    /// Of this home, in a chat with others.
    Mine,
    /// Of the home with this name.
    Of(&'a str),
}

impl<'a> Whose<'a> {
    /// `home` is another home.
    pub fn new(home: Option<&'a str>, chat: &ChatView) -> Self {
        match home {
            Some(home) => Self::Of(home),
            None if chat.homes.len() < 2 => Self::Ours,
            None => Self::Mine,
        }
    }
}

/// For the middle of a sentence: “the assistant”, “your assistant”, “the assistant from The Hansens”, or its name.
pub fn called(name: &str, whose: Whose) -> String {
    let name = Some(name).filter(|name| *name != ASSISTANT && !name.is_empty());
    match (name, whose) {
        (None, Whose::Ours) => "the assistant".into(),
        (None, Whose::Mine) => "your assistant".into(),
        (Some(name), Whose::Ours | Whose::Mine) => name.into(),
        (name, Whose::Of(home)) => format!("{} from {home}", name.unwrap_or("the assistant")),
    }
}

/// Over what it says: “Assistant”, or “Assistant · The Hansens” for that of another home.
pub fn label(name: &str, home: Option<&str>) -> String {
    let name = if name.is_empty() { ASSISTANT } else { name };
    home.map_or_else(|| name.to_owned(), |home| format!("{name} · {home}"))
}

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

fn each_called(chat: &ChatView) -> impl Iterator<Item = String> {
    chat.ais().map(|ai| called(&ai.name, Whose::new(ai.home.as_deref(), chat)))
}

/// Everybody who can read a chat besides the people in it, such as “your assistant and Hubert from The Hansens”.
pub fn all_called(chat: &ChatView) -> String {
    listed(each_called(chat).collect())
}

/// Everybody who can read a chat.
pub fn readers(chat: &ChatView) -> String {
    listed(std::iter::once("the people in this chat".to_owned()).chain(each_called(chat)).collect())
}

/// Such as “Alice, Bob and Emma”.
fn listed(mut all: Vec<String>) -> String {
    match (all.pop(), all.as_slice()) {
        (None, _) => String::new(),
        (Some(only), []) => only,
        (Some(last), others) => format!("{} and {last}", others.join(", ")),
    }
}

/// What the home of an assistant is called, if it is another one.
fn elsewhere(home: &HomeView) -> Option<&str> {
    (!home.is_mine).then_some(home.name.as_str())
}

/// In a chat with several homes.
pub fn whose(home: &HomeView) -> Whose<'_> {
    elsewhere(home).map_or(Whose::Mine, Whose::Of)
}

/// The name of an assistant that may not be in the chat yet.
fn name_of(chat: &ChatView, home: &HomeView, cx: &App) -> SharedString {
    match home.ai {
        HomeAi::Here(ai) => chat.member(ai).map(|ai| ai.name.clone().into()).unwrap_or_default(),
        _ if home.is_mine => HomeAssistant::name(cx),
        _ => ASSISTANT.into(),
    }
}

/// The model behind the newest answer of an AI, and where that runs. Only its own home knows what it will use next.
fn last_model(chat: &ChatView, ai: Address) -> Option<String> {
    let by =
        chat.messages.iter().rev().filter(|message| message.from == ai).find_map(|message| match &message.body {
            Body::Text { answer: Some(answer), .. } => answer.made.as_ref().map(|made| &made.by),
            _ => None,
        })?;
    Some(format!("{} ({})", by.name, if by.at_home { "local" } else { &by.provider }))
}

fn homes_called(chat: &ChatView, homes: &[HubKey]) -> String {
    let homes = chat.homes.iter().filter(|home| homes.contains(&home.key));
    listed(homes.map(|home| home.name.clone()).collect())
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

/// A line for the assistant of each home in a chat with several, with what it does there.
pub fn list(chat: &ChatView, cx: &App) -> AnyElement {
    let id = chat.id;
    let me = chat.my_home().map(|home| home.key);
    let rows = chat.homes.iter().enumerate().map(|(index, home)| {
        let key = home.key;
        let (words, asks_me) = match &home.ai {
            HomeAi::Not => ("Not in this chat".to_owned(), false),
            HomeAi::Here(ai) => {
                let model = last_model(chat, *ai).map(|model| format!(" · {model}")).unwrap_or_default();
                (format!("Can read this chat{model}"), false)
            }
            HomeAi::Asked { by, missing } if me.is_some_and(|me| missing.contains(&me)) => {
                (format!("{} wants to add it", who_asked(chat, *by)), true)
            }
            HomeAi::Asked { missing, .. } => {
                (format!("Waiting for {} to allow it", homes_called(chat, missing)), false)
            }
        };
        let name = name_of(chat, home, cx);
        let control = match asks_me {
            true => allow_and_deny(id, index, key).into_any_element(),
            false => {
                let on = home.ai != HomeAi::Not;
                let name = format!("Include {}", called(&name, whose(home)));
                on_off(("assistant-of", index), name, on, cx, move |on, _, cx| want(id, key, on, cx)).into_any_element()
            }
        };
        row(index, &name, home, home.ai != HomeAi::Not, &words, cx).child(control)
    });
    card(rows.collect(), Some(LATER), cx)
}

/// The assistant of a home, for a list of them.
pub fn row(index: usize, name: &str, home: &HomeView, is_lit: bool, words: &str, cx: &App) -> Div {
    let style = cx.style();
    let face = ai_face(index as u64, elsewhere(home), px(36.), Default::default(), cx);
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(div().flex_none().when(!is_lit, |this| this.opacity(0.45)).child(face))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_body(&style)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(label(name, Some(home.name.as_str()).filter(|home| !home.is_empty()))),
                )
                .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(words.to_owned())),
        )
}

/// `more` comes after what is the same everywhere.
pub fn card(rows: Vec<Div>, more: Option<&str>, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .p(px(16.))
        .rounded(px(18.))
        .bg(c.subtle_hover)
        .border_1()
        .border_color(c.divider)
        .child(div().text_strong(&style).child("Assistants"))
        .children(rows)
        .child(div().text_note(&style).child([BETWEEN_HOMES].into_iter().chain(more).collect::<Vec<_>>().join(" ")))
        .into_any_element()
}

fn who_asked(chat: &ChatView, by: Address) -> &str {
    chat.member(by).map_or("Someone", |who| first_name(&who.name))
}

/// What this home is asked for, in one line for those who are not looking at the chat: “Kari wants to add your
/// assistant”, with the home of that assistant.
pub fn asked(chat: &ChatView) -> impl Iterator<Item = (HubKey, String)> {
    chat.asks_me().filter_map(|home| match &home.ai {
        HomeAi::Asked { by, .. } => {
            Some((home.key, format!("{} wants to add {}", who_asked(chat, *by), called("", whose(home)))))
        }
        _ => None,
    })
}

/// The assistants that wait for a yes from this home, each with what a yes means.
pub fn requests(chat: &ChatView, cx: &App) -> Vec<AnyElement> {
    let style = cx.style();
    let id = chat.id;
    let me = chat.my_home().map(|home| home.key);
    let people = chat.members.iter().filter(|it| it.role != MemberRole::Ai && Some(it.address.home) == me);
    let speaks_for_more = people.count() > 1;
    let card = |(index, home): (usize, &HomeView)| {
        let HomeAi::Asked { by, missing } = &home.ai else { return div().into_any_element() };
        let who = who_asked(chat, *by);
        let name = name_of(chat, home, cx);
        let (title, words) = match elsewhere(home) {
            None => (
                format!("{who} wants to add your assistant to this chat"),
                "It would read new messages here on your hub, using the AI service you've chosen, and count toward your \
                 AI usage. It can't use anything from your home while people from other homes are in the chat."
                    .to_owned(),
            ),
            Some(whose) => (
                format!("{who} wants to add {} to this chat", called(&name, Whose::Of(whose))),
                format!(
                    "It would read new messages here on the hub of {whose}, using the AI service they've chosen. It \
                     can't read earlier messages or anything from your home."
                ),
            ),
        };
        let others: Vec<HubKey> = missing.iter().filter(|home| Some(**home) != me).copied().collect();
        let mut more = vec!["Everyone sees what it writes, and anyone can remove it.".to_owned()];
        if speaks_for_more {
            more.push("Your answer counts for everyone from your home.".into());
        }
        if !others.is_empty() {
            more.push(format!(
                "{} also {} to allow it.",
                homes_called(chat, &others),
                match others.len() {
                    1 => "has",
                    _ => "have",
                }
            ));
        }
        div()
            .relative()
            .w_full()
            .mb(px(10.))
            .rounded(px(22.))
            .child(glass(px(22.)))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_start()
                    .gap(px(14.))
                    .p(px(16.))
                    .child(ai_face(1_000 + index as u64, elsewhere(home), px(40.), Default::default(), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_strong(&style).child(title))
                            .child(div().text_note(&style).child(words))
                            .child(div().text_note(&style).child(more.join(" ")))
                            .child(allow_and_deny(id, 1_000 + index, home.key).pt(px(8.))),
                    ),
            )
            .appears(("assistant-request", index))
            .into_any_element()
    };
    chat.asks_me().enumerate().map(card).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_knows_which_assistant_is_meant() {
        assert_eq!(called("Assistant", Whose::Ours), "the assistant");
        assert_eq!(called("Assistant", Whose::Mine), "your assistant");
        assert_eq!(called("Assistant", Whose::Of("The Hansens")), "the assistant from The Hansens");
        assert_eq!(called("Hubert", Whose::Mine), "Hubert");
        assert_eq!(called("Hubert", Whose::Of("The Hansens")), "Hubert from The Hansens");
        assert_eq!(label("Hubert", None), "Hubert");
        assert_eq!(label("", Some("The Hansens")), "Assistant · The Hansens");
        let all = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(listed(all[..1].to_vec()), "a");
        assert_eq!(listed(all.to_vec()), "a, b and c");
    }
}
