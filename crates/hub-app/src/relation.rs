//! What somebody is to the person who uses the app, such as their mother. Everybody says that for themselves, and nobody
//! else sees it.

use gpui_kit::component::Selectable;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, Focusable, SharedString, Window, div, px};
use hub_client::protocol::contacts::{Introduce, Whom};
use hub_ui::{
    ActiveStyle, Asked, Button, Field, Notice, StyledText, Tone, close_dialog, dialog_buttons, open_dialog, smooth,
};
use uuid::Uuid;

use crate::{Account, failure, online, words::capital};

/// For whoever does not want to type. Any other word is as good.
const USUAL: [&str; 12] = [
    "mother",
    "father",
    "partner",
    "child",
    "brother",
    "sister",
    "grandmother",
    "grandfather",
    "friend",
    "colleague",
    "teacher",
    "doctor",
];

/// Such as `Your mother`, or nothing if nobody has said what they are.
pub fn your(relation: &str) -> Option<String> {
    (!relation.is_empty()).then(|| format!("Your {relation}"))
}

/// A line for what somebody is, with the usual words under it.
pub struct Relation {
    field: Entity<InputState>,
}

/// Somebody pressed Enter in it.
pub struct Entered;

impl EventEmitter<Entered> for Relation {}

impl Relation {
    pub fn new(relation: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let relation = relation.to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Such as mother").default_value(relation));
        cx.subscribe(&field, |_, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => cx.emit(Entered),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { field }
    }

    pub fn value(&self, cx: &App) -> String {
        self.field.read(cx).value().trim().to_owned()
    }

    pub fn set(&self, relation: &str, window: &mut Window, cx: &mut App) {
        let relation = relation.to_owned();
        self.field.update(cx, |field, cx| field.set_value(relation, window, cx));
    }
}

impl Render for Relation {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.value(cx).to_lowercase();
        let usual = USUAL.iter().enumerate().map(|(index, word)| {
            let is_it = now == *word;
            Button::new(("usual", index), capital(word)).small().selected(is_it).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.set(if is_it { "" } else { word }, window, cx);
                    cx.notify();
                },
            ))
        });
        let usual: Vec<_> = usual.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Field::new(&self.field, "Relation to you (optional)"))
            .child(div().flex().flex_wrap().gap(px(6.)).children(usual))
    }
}

/// Asks what somebody at home or a contact is to the person.
pub fn ask_relation(id: Uuid, name: SharedString, relation: &str, window: &mut Window, cx: &mut App) {
    let relation = relation.to_owned();
    let title = format!("Who is {name} to you?");
    let make = move |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| Form::new(id, &relation, window, cx));
        let focus = form.read(cx).relation.read(cx).field.focus_handle(cx);
        Asked::focused(form, focus)
    };
    open_dialog(title, px(440.), make, window, cx);
}

struct Form {
    id: Uuid,
    relation: Entity<Relation>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Form {
    fn new(id: Uuid, relation: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let relation = cx.new(|cx| Relation::new(relation, window, cx));
        cx.subscribe_in(&relation, window, |this, _, _: &Entered, window, cx| this.save(window, cx)).detach();
        Self { id, relation, busy: false, trouble: None }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let relation = Some(self.relation.read(cx).value(cx));
        let said = Introduce { address: None, who: Some(Whom::Known(self.id)), relation };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.introduce(&said).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let why = "Your assistant then understands you when you write “my mother” or “my doctor”. Only you see this. \
                   Everyone at home says for themselves who someone is to them.";
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.relation.clone())
            .child(div().text_caption(&style).child(why))
            .child(smooth("trouble").in_gap(px(16.)).children(trouble))
            .child(dialog_buttons(
                Button::new("save-relation", "Save")
                    .primary()
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::new("no-relation", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
