//! What a server wants to know while it does something, as a form in the chat. The questions are in the words of the server,
//! so the form always says who asks and who gets the answer.

use std::collections::BTreeSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, px};
use hub_client::protocol::connectors::{Field as Asked, FieldKind, Form, FormAnswers, Page};
use hub_ui::{ActiveStyle, Button, Choice, Field, Icon, Kind, Notice, StyledText, Tone, letter_tile, on_off, smooth};
use serde_json::{Value, json};

pub struct Questions {
    form: Form,
    /// What somebody has filled in, in the order of the questions and their fields.
    filled: Vec<Vec<Filled>>,
    /// The pages that they have opened, which is all that the server wants to hear.
    opened: BTreeSet<usize>,
    is_sending: bool,
    trouble: Option<SharedString>,
    _listens: Vec<Subscription>,
}

enum Filled {
    Text(Entity<InputState>),
    YesNo(bool),
    One(Option<usize>),
    Many(BTreeSet<usize>),
}

pub enum Answered {
    Filled(FormAnswers),
    /// They don't want to say it. The server may go on without it.
    Declined,
}

impl EventEmitter<Answered> for Questions {}

impl Questions {
    pub fn new(form: Form, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut listens = Vec::new();
        let mut fill = |field: &Asked| {
            let given = field.default.as_ref();
            match &field.kind {
                FieldKind::YesNo => Filled::YesNo(given.and_then(Value::as_bool).unwrap_or_default()),
                FieldKind::Choice { choices, is_many: false } => {
                    Filled::One(choices.iter().position(|choice| given.is_some_and(|given| *given == choice.value)))
                }
                FieldKind::Choice { choices, is_many: true } => {
                    let given = given.and_then(Value::as_array).cloned().unwrap_or_default();
                    let chosen = choices.iter().enumerate().filter(|(_, one)| given.iter().any(|it| *it == one.value));
                    Filled::Many(chosen.map(|(at, _)| at).collect())
                }
                FieldKind::Text { example, .. } => {
                    let text = given.and_then(Value::as_str).unwrap_or_default().to_owned();
                    let state = text_field(text, example.clone(), window, cx);
                    listens.push(listen(&state, cx));
                    Filled::Text(state)
                }
                FieldKind::Number { .. } => {
                    let state = text_field(given.map(Value::to_string).unwrap_or_default(), None, window, cx);
                    listens.push(listen(&state, cx));
                    Filled::Text(state)
                }
            }
        };
        let filled = form.questions.iter().map(|question| question.fields.iter().map(&mut fill).collect()).collect();
        Self { form, filled, opened: BTreeSet::new(), is_sending: false, trouble: None, _listens: listens }
    }

    /// The hub has not taken the answer, so somebody can change it.
    pub fn did_not_arrive(&mut self, cx: &mut Context<Self>) {
        self.is_sending = false;
        cx.notify();
    }

    fn answers(&self, cx: &App) -> Result<FormAnswers, SharedString> {
        let mut answers = FormAnswers::new();
        for (at, question) in self.form.questions.iter().enumerate() {
            if question.page.is_some() && !self.opened.contains(&at) {
                return Err("Open the page first.".into());
            }
            let given = answers.entry(question.key.clone()).or_default();
            for (field, filled) in question.fields.iter().zip(&self.filled[at]) {
                if let Some(value) = value_of(field, filled, cx)? {
                    given.insert(field.name.clone(), value);
                }
            }
        }
        match self.form.missing(&answers) {
            Some(label) => Err(format!("Fill in “{label}”.").into()),
            None => Ok(answers),
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.is_sending {
            return;
        }
        match self.answers(cx) {
            Ok(answers) => {
                (self.is_sending, self.trouble) = (true, None);
                cx.emit(Answered::Filled(answers));
            }
            Err(why) => self.trouble = Some(why),
        }
        cx.notify();
    }

    fn set(&mut self, question: usize, field: usize, filled: Filled, cx: &mut Context<Self>) {
        self.filled[question][field] = filled;
        self.trouble = None;
        cx.notify();
    }

    fn field(&self, question: usize, at: usize, field: &Asked, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let label = if field.is_needed { field.label.clone() } else { format!("{} (optional)", field.label) };
        let id = format!("{question}-{at}");
        let below = field.about.clone().map(|about| div().text_caption(&style).child(about));
        let this = cx.weak_entity();
        match (&self.filled[question][at], &field.kind) {
            (Filled::Text(state), _) => {
                let shown = Field::new(state, label);
                match &field.about {
                    Some(about) => shown.hint(about.clone()),
                    None => shown,
                }
                .into_any_element()
            }
            (Filled::One(chosen), FieldKind::Choice { choices, .. }) => {
                let options = choices.iter().map(|choice| choice.label.clone().into()).collect();
                let choice = Choice::new(SharedString::from(id), options, *chosen).label(label).placeholder("Choose…");
                let choice = choice.on_pick(move |picked, _, cx| {
                    let _ = this.update(cx, |this, cx| this.set(question, at, Filled::One(Some(picked)), cx));
                });
                div().flex().flex_col().gap(px(5.)).child(choice).children(below).into_any_element()
            }
            (Filled::Many(chosen), FieldKind::Choice { choices, .. }) => {
                let rows = choices.iter().enumerate().map(|(index, choice)| {
                    let (this, mut now) = (this.clone(), chosen.clone());
                    let is_on = !now.insert(index);
                    if is_on {
                        now.remove(&index);
                    }
                    let id = SharedString::from(format!("{id}-{index}"));
                    line(choice.label.clone(), None, cx).child(on_off(
                        id,
                        choice.label.clone(),
                        is_on,
                        cx,
                        move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| this.set(question, at, Filled::Many(now.clone()), cx));
                        },
                    ))
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().text_label(&style).child(label))
                    .children(rows.collect::<Vec<_>>())
                    .children(below)
                    .into_any_element()
            }
            (Filled::YesNo(is_on), _) => {
                let turn = move |on: bool, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.set(question, at, Filled::YesNo(on), cx));
                };
                line(field.label.clone(), field.about.clone(), cx)
                    .child(on_off(SharedString::from(id), field.label.clone(), *is_on, cx, turn))
                    .into_any_element()
            }
            // Its kind and what is filled in come from the same place.
            _ => div().into_any_element(),
        }
    }

    fn page(&self, at: usize, page: &Page, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let address = page.address.clone();
        let is_open = self.opened.contains(&at);
        let words = match is_open {
            true => format!("When you're done on {}, select Continue.", page.site),
            false => format!("This opens {} in your browser. Your assistant can't see what you do there.", page.site),
        };
        let label = if is_open { "Open again".to_owned() } else { format!("Open {}", page.site) };
        let open = Button::new(("open", at), label).icon(Icon::Globe).on_click(cx.listener(move |this, _, _, cx| {
            cx.open_url(&address);
            this.opened.insert(at);
            this.trouble = None;
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_caption(&style).child(words))
            .child(div().flex().child(open))
            .into_any_element()
    }
}

fn text_field(
    text: String,
    example: Option<String>,
    window: &mut Window,
    cx: &mut Context<Questions>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        if let Some(example) = example {
            state = state.placeholder(example);
        }
        state.set_value(text, window, cx);
        state
    })
}

fn listen(state: &Entity<InputState>, cx: &mut Context<Questions>) -> Subscription {
    cx.subscribe(state, |this, _, event: &InputEvent, cx| match event {
        InputEvent::PressEnter { .. } => this.send(cx),
        InputEvent::Change if this.trouble.take().is_some() => cx.notify(),
        _ => {}
    })
}

/// A row that says what a switch at its end is for.
fn line(title: String, about: Option<String>, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    div().flex().items_center().gap(px(12.)).child(
        div()
            .flex_1()
            .min_w_0()
            .child(div().text_body(&style).child(title))
            .children(about.map(|about| div().text_caption(&style).child(about))),
    )
}

/// What goes to the server, or why it can't. Nothing for what is left empty.
fn value_of(field: &Asked, filled: &Filled, cx: &App) -> Result<Option<Value>, SharedString> {
    let label = &field.label;
    match (filled, &field.kind) {
        (Filled::Text(state), FieldKind::Number { least, most, is_whole }) => {
            let text = state.read(cx).value().trim().replace(',', ".");
            if text.is_empty() {
                return Ok(None);
            }
            let is_fine = |number: f64| {
                least.is_none_or(|least| number >= least)
                    && most.is_none_or(|most| number <= most)
                    && number.is_finite()
            };
            let number = text.parse::<f64>().ok().filter(|number| is_fine(*number));
            let number = number.filter(|number| !is_whole || number.fract() == 0.);
            let range = match (least, most) {
                (Some(least), Some(most)) => format!(" from {least} to {most}"),
                (Some(least), None) => format!(", {least} or more"),
                (None, Some(most)) => format!(", {most} or less"),
                (None, None) => String::new(),
            };
            let kind = if *is_whole { "a whole number" } else { "a number" };
            match number {
                Some(_) if *is_whole => Ok(text.parse::<f64>().ok().map(|number| json!(number as i64))),
                Some(number) => Ok(Some(json!(number))),
                None => Err(format!("Enter {kind}{range} for “{label}”.").into()),
            }
        }
        (Filled::Text(state), FieldKind::Text { most, .. }) => {
            let text = state.read(cx).value().trim().to_owned();
            match most {
                Some(most) if text.chars().count() > *most as usize => {
                    Err(format!("“{label}” can have {most} characters.").into())
                }
                _ => Ok((!text.is_empty()).then(|| json!(text))),
            }
        }
        (Filled::YesNo(is_on), _) => Ok(Some(json!(is_on))),
        (Filled::One(chosen), FieldKind::Choice { choices, .. }) => {
            Ok(chosen.and_then(|at| choices.get(at)).map(|choice| json!(choice.value)))
        }
        (Filled::Many(chosen), FieldKind::Choice { choices, .. }) => {
            let values: Vec<_> = chosen.iter().filter_map(|at| choices.get(*at)).map(|one| &one.value).collect();
            Ok(Some(json!(values)))
        }
        _ => Ok(None),
    }
}

impl Render for Questions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let connector = self.form.connector.clone();
        let form = self.form.clone();
        let questions = form.questions.iter().enumerate().map(|(at, question)| {
            let fields = question.fields.iter().enumerate().map(|(index, field)| self.field(at, index, field, cx));
            let fields: Vec<_> = fields.collect();
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().text_body(&style).child(question.message.clone()))
                .children(question.page.as_ref().map(|page| self.page(at, page, cx)))
                .children(fields)
        });
        let questions: Vec<_> = questions.collect();
        let has_fields = form.questions.iter().any(|question| !question.fields.is_empty());
        let gets = has_fields.then(|| {
            let words = format!("{connector} gets your answer. Don't enter passwords here.");
            div().text_caption(&style).child(words)
        });
        let send = Button::new("send", "Continue")
            .primary()
            .busy(self.is_sending)
            .on_click(cx.listener(|this, _, _, cx| this.send(cx)));
        let decline = Button::new("decline", "Skip").kind(Kind::Subtle).disabled(self.is_sending);
        let decline = decline.on_click(cx.listener(|this, _, _, cx| {
            this.is_sending = true;
            cx.emit(Answered::Declined);
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(letter_tile(&connector, px(28.), cx))
                    .child(div().flex_1().min_w_0().text_strong(&style).child(format!("{connector} asks"))),
            )
            .children(questions)
            .children(gets)
            .child(
                smooth("trouble")
                    .in_gap(px(14.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(div().flex().items_center().gap(px(8.)).child(send).child(div().flex_1()).child(decline))
    }
}
