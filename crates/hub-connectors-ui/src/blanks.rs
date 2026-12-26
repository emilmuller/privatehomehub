//! What to fill in before a server can be used, such as an API key.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Subscription, Window, div, px};
use hub_client::protocol::connectors::{Answers, Blank};
use hub_ui::{Choice, Field, Icon};

pub struct Blanks {
    all: Vec<(Blank, Filled)>,
    _listens: Vec<Subscription>,
}

enum Filled {
    Text(Entity<InputState>),
    Choice(Option<usize>),
}

pub enum Typed {
    Changed,
    /// Somebody pressed Enter.
    Done,
}

impl EventEmitter<Typed> for Blanks {}

impl Blanks {
    /// `given` has what is filled in already. Nobody sees a key again, so of those it only knows that there is one.
    pub fn new(
        blanks: &[Blank],
        given: impl Fn(&Blank) -> Option<Option<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut listens = Vec::new();
        let all = blanks.iter().map(|blank| {
            let known = given(blank);
            let now = known.clone().flatten().or_else(|| blank.default.clone()).unwrap_or_default();
            if !blank.choices.is_empty() {
                return (blank.clone(), Filled::Choice(blank.choices.iter().position(|choice| *choice == now)));
            }
            let has_key = blank.is_secret && known.is_some();
            let field = cx.new(|cx| {
                let mut field = InputState::new(window, cx);
                if has_key {
                    field = field.placeholder("Saved. Enter a new one to replace it.");
                }
                field.set_value(now, window, cx);
                field.set_masked(blank.is_secret, window, cx);
                field
            });
            listens.push(cx.subscribe(&field, |_, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.emit(Typed::Changed),
                InputEvent::PressEnter { .. } => cx.emit(Typed::Done),
                _ => {}
            }));
            (blank.clone(), Filled::Text(field))
        });
        Self { all: all.collect(), _listens: listens }
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// What somebody has filled in, without what they left empty.
    pub fn answers(&self, cx: &App) -> Answers {
        let filled = self.all.iter().filter_map(|(blank, filled)| {
            let value = match filled {
                Filled::Text(field) => field.read(cx).value().trim().to_owned(),
                Filled::Choice(at) => blank.choices.get((*at)?)?.clone(),
            };
            (!value.is_empty()).then(|| (blank.name.clone(), value))
        });
        filled.collect()
    }

    /// The label of the first one that is needed and still empty.
    pub fn missing(&self, has: impl Fn(&str) -> bool, cx: &App) -> Option<&str> {
        let answers = self.answers(cx);
        let mut empty = self.all.iter().filter(|(blank, _)| blank.is_needed && !answers.contains_key(&blank.name));
        empty.find(|(blank, _)| !has(&blank.name)).map(|(blank, _)| &*blank.label)
    }
}

impl Render for Blanks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = self.all.iter().enumerate().map(|(index, (blank, filled))| -> AnyElement {
            let label = if blank.is_needed { blank.label.clone() } else { format!("{} (optional)", blank.label) };
            match filled {
                Filled::Text(state) => {
                    let field = Field::new(state, label);
                    let field = match &blank.about {
                        Some(about) => field.hint(about.clone()),
                        None => field,
                    };
                    if blank.is_secret { field.icon(Icon::Key).password() } else { field }.into_any_element()
                }
                Filled::Choice(at) => {
                    let this = cx.weak_entity();
                    let options = blank.choices.iter().map(|choice| choice.clone().into()).collect();
                    let pick = move |picked: usize, _: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| {
                            this.all[index].1 = Filled::Choice(Some(picked));
                            cx.emit(Typed::Changed);
                            cx.notify();
                        });
                    };
                    Choice::new(("blank", index), options, *at)
                        .label(label)
                        .placeholder("Choose…")
                        .on_pick(pick)
                        .into_any_element()
                }
            }
        });
        div().flex().flex_col().gap(px(14.)).children(fields.collect::<Vec<_>>())
    }
}
