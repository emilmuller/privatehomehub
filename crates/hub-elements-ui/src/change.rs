//! What people can do with a program themselves: say what should be different about it, or delete it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, failure, online, seen_by};
use hub_client::protocol::{
    Audience,
    screens::{Screen, Twin},
};
use hub_ui::{Asked, Button, Sure, close_dialog, dialog_buttons, open_dialog};
use uuid::Uuid;

use crate::own;

/// One of the programs that share a place.
#[derive(Clone)]
pub struct Half {
    pub id: Uuid,
    pub name: String,
    pub audience: Audience,
    /// Whether it is in the place of a page of ours.
    pub replaces: bool,
    /// Set if it is an element that others show, see [`Screen::element`].
    pub tag: Option<String>,
    /// Who sees this one, if there is another one with the same name.
    whose: Option<String>,
}

impl Half {
    /// The one with this id, or else the first.
    pub fn of(screen: &Screen, id: Uuid, cx: &App) -> Self {
        let Twin { id, audience } =
            screen.all().find(|one| one.id == id).unwrap_or(Twin { id: screen.id, audience: screen.audience });
        let whose = (!screen.others.is_empty()).then(|| match audience {
            Audience::Home => "everyone at home can see".into(),
            Audience::Private => "only I can see".into(),
            Audience::Circle(_) => {
                let people = seen_by(audience, cx);
                match people.strip_prefix("You and ").or_else(|| people.strip_prefix("You, ")) {
                    Some(others) => format!("only {others} and I can see"),
                    None => format!("only “{people}” can see"),
                }
            }
        });
        let (name, tag) = (screen.name.clone(), screen.element.clone());
        Self { id, name, audience, replaces: screen.replaces.is_some(), tag, whose }
    }

    /// What the AI calls it, also inside of a sentence.
    pub fn for_the_ai(&self) -> String {
        let what = match &self.tag {
            Some(tag) => format!("element <{tag}>, “{}”", self.name),
            None => format!("screen “{}”", self.name),
        };
        match &self.whose {
            Some(whose) => format!("{what}, which {whose}"),
            None => what,
        }
    }
}

/// `failed` gets the words for what went wrong.
pub fn ask_to_remove(
    half: Half,
    failed: impl Fn(SharedString, &mut App) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let id = half.id;
    let who = match half.audience {
        Audience::Home => "everyone at home",
        Audience::Private => "you",
        Audience::Circle(_) => "everyone who can see it",
    };
    let (title, question, button) = match (half.replaces, &half.tag) {
        (true, _) => {
            let question =
                format!("This deletes “{}” for {who}. You can undo this in Settings > Customize.", half.name);
            ("Restore the original page?".into(), question, "Restore")
        }
        (false, tag) => {
            let question = match tag {
                Some(_) => "Answers and pages that use it will only show its text. You can undo this below.",
                None => "The data isn't deleted. You can undo this in Settings > Customize.",
            };
            (format!("Delete {}?", half.name), format!("This deletes it for {who}. {question}"), "Delete")
        }
    };
    let then = move |cx: &mut App| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_screen(id).await });
        let failed = failed.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = answer.await {
                cx.update(|cx| {
                    let words = failure(&error, cx);
                    failed(words, cx);
                });
            }
        })
        .detach();
    };
    match button {
        "Delete" => Sure::lose(title, question, button, then, window, cx),
        _ => Sure::ask(title, question, button, "Cancel", then, window, cx),
    }
}

/// Where people say what should be different. The AI does it in a conversation.
struct Wish {
    /// What it is about, as the AI calls it.
    what: String,
    text: Entity<InputState>,
}

impl Wish {
    fn send(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wish = self.text.read(cx).value().trim().to_owned();
        if wish.is_empty() {
            return;
        }
        close_dialog(window, cx);
        own::ask(format!("Change {}: {wish}", self.what), cx);
    }
}

impl Render for Wish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = cx.listener(|this, _, window, cx| this.send(window, cx));
        div().flex().flex_col().gap(px(16.)).child(hub_ui::Field::new(&self.text, "What do you want to change?")).child(
            dialog_buttons(
                Button::new("ask", "Ask the AI").primary().on_click(send),
                Button::cancel("no").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ),
        )
    }
}

pub fn ask_for_change(half: Half, window: &mut Window, cx: &mut App) {
    let hint = match half.tag {
        Some(_) => "For example: make the time larger, or use calmer colors",
        None => "For example: sort it by shop, or add a column for who buys it",
    };
    ask_to_change(format!("Change {}", half.name), format!("the {}", half.for_the_ai()), hint, window, cx);
}

/// The same for anything else. `what` is how the AI calls it inside of a sentence.
pub fn ask_to_change(
    title: impl Into<SharedString>,
    what: String,
    hint: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let make = move |window: &mut Window, cx: &mut Context<Wish>| {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&text, window, |this: &mut Wish, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
        })
        .detach();
        Wish { what: what.clone(), text }
    };
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| make(window, cx));
        let focus = view.read(cx).text.focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog(title, px(460.), make, window, cx);
}
