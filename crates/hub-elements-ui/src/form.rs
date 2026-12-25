//! Fields to fill in. What was typed stays when the screen changes around it.

use gpui_kit::component::{
    date_picker::{DatePickerEvent, DatePickerState},
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, WeakEntity, Window, div, px};
use hub_client::protocol::screens::{Act, Doing, Field, FieldKind, Form};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, DateField, Icon, LongField, Notice, Picked, StyledText, Tone, close_dialog,
    date_state, dialog_buttons, dialog_content, switch,
};
use jiff::civil::{Date, Time};
use serde_json::{Map, Value};

use crate::live::Live;

pub struct FormView {
    form: Form,
    in_dialog: bool,
    fields: Vec<Entry>,
    page: WeakEntity<Live>,
    trouble: Option<SharedString>,
    /// The hub has not answered yet.
    is_sending: bool,
    /// The AI has the answers. They stay to be seen, because the conversation goes on below.
    is_told: bool,
    /// What the hub knows already. Only for a form that is saved without a button.
    saved: Option<Map<String, Value>>,
}

/// What somebody has put into a field.
enum Entry {
    Line(Entity<InputState>),
    Long(Entity<TextareaState>),
    Date(Entity<DatePickerState>),
    Choice(Option<usize>),
    Switch(bool),
}

impl Entry {
    /// Whether somebody is still typing here, or has just typed what the hub says now. Then the caret stays where it is.
    fn is_busy(&self, old: &Field, new: &Field, window: &Window, cx: &App) -> bool {
        let (text, focus) = match self {
            Self::Line(input) => (input.read(cx).value(), input.focus_handle(cx)),
            Self::Long(input) => (input.read(cx).value(), input.focus_handle(cx)),
            _ => return false,
        };
        old.kind == new.kind && (focus.is_focused(window) || text.trim() == text_of(&new.value))
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl FormView {
    pub fn new(
        form: Form,
        in_dialog: bool,
        page: WeakEntity<Live>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            form,
            in_dialog,
            fields: Vec::new(),
            page,
            trouble: None,
            is_sending: false,
            is_told: false,
            saved: None,
        };
        this.start(window, cx);
        this.saved = this.values(cx).ok();
        this
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields = self.form.fields.iter().map(|field| entry(field, window, cx)).collect();
    }

    /// Ready for the next one. In a quick form, what was picked is often the same again, such as whom things are for.
    ///
    /// Gives back what was filled in.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Entry> {
        let is_quick = self.is_quick();
        let next = self.form.fields.iter().zip(&self.fields).map(|(field, old)| match old {
            Entry::Choice(picked) if is_quick => Entry::Choice(*picked),
            _ => entry(field, window, cx),
        });
        let next = next.collect();
        // The hands are still on the keyboard.
        let filled = std::mem::replace(&mut self.fields, next);
        if let Some(focus) = self.focus(cx) {
            window.focus(&focus, cx);
        }
        filled
    }

    /// Whether nobody has typed anything since it started.
    fn is_untouched(&self, cx: &App) -> bool {
        self.form.fields.iter().zip(&self.fields).all(|(field, entry)| match entry {
            Entry::Line(input) if field.kind != FieldKind::Time => *input.read(cx).value() == *text_of(&field.value),
            Entry::Long(input) => *input.read(cx).value() == *text_of(&field.value),
            _ => true,
        })
    }

    /// The screen has changed. Only fields that mean something else now start over.
    pub fn update(&mut self, form: &Form, window: &mut Window, cx: &mut Context<Self>) {
        if self.form == *form {
            return;
        }
        let mut before: Vec<Option<(Field, Entry)>> =
            std::mem::take(&mut self.form.fields).into_iter().zip(self.fields.drain(..)).map(Some).collect();
        self.form = form.clone();
        self.is_told = false;
        self.fields = form
            .fields
            .iter()
            .map(|field| {
                let same = before.iter_mut().find(|old| {
                    old.as_ref().is_some_and(|(old, entry)| {
                        old == field || form.live && old.name == field.name && entry.is_busy(old, field, window, cx)
                    })
                });
                same.and_then(Option::take).map_or_else(|| entry(field, window, cx), |(_, entry)| entry)
            })
            .collect();
        self.saved = self.values(cx).ok();
        cx.notify();
    }

    /// Where typing starts.
    pub fn focus(&self, cx: &App) -> Option<FocusHandle> {
        self.fields.iter().find_map(|entry| match entry {
            Entry::Line(input) => Some(input.focus_handle(cx)),
            Entry::Long(input) => Some(input.focus_handle(cx)),
            _ => None,
        })
    }

    fn values(&self, cx: &App) -> Result<Map<String, Value>, String> {
        let mut values = Map::new();
        for (field, entry) in self.form.fields.iter().zip(&self.fields) {
            let name = if field.label.is_empty() { &field.name } else { &field.label };
            let value = match entry {
                Entry::Line(input) => {
                    let text = input.read(cx).value().trim().to_owned();
                    match field.kind {
                        _ if text.is_empty() => Value::Null,
                        FieldKind::Number => {
                            let number = text.replace(' ', "").replace(',', ".").parse::<f64>().ok();
                            let number = number.filter(|number| number.is_finite());
                            let number = number.ok_or_else(|| format!("{name}: enter a number"))?;
                            if number.fract() == 0. && number.abs() < 1e15 {
                                Value::from(number as i64)
                            } else {
                                Value::from(number)
                            }
                        }
                        FieldKind::Time => {
                            let time =
                                read_time(&text).ok_or_else(|| format!("{name}: enter a time, such as 18:30"))?;
                            time.strftime("%H:%M").to_string().into()
                        }
                        _ => text.into(),
                    }
                }
                Entry::Long(input) => match input.read(cx).value().trim() {
                    "" => Value::Null,
                    text => text.into(),
                },
                Entry::Date(state) => match state.read(cx).date().start() {
                    Some(date) => date.to_string().into(),
                    None => Value::Null,
                },
                Entry::Choice(picked) => {
                    picked.and_then(|index| field.options.get(index)).map_or(Value::Null, |o| o.value.clone().into())
                }
                Entry::Switch(on) => (*on).into(),
            };
            if value.is_null() && !field.optional {
                return Err(if field.label.is_empty() {
                    "Enter some text".into()
                } else {
                    format!("Fill in “{name}”")
                });
            }
            values.insert(field.name.clone(), value);
        }
        Ok(values)
    }

    /// The AI reads the answers like a person would, under the words that stand over the fields.
    fn in_words(&self, values: Map<String, Value>) -> Map<String, Value> {
        let named = values.into_iter().map(|(name, value)| {
            let Some(field) = self.form.fields.iter().find(|field| field.name == name) else { return (name, value) };
            let picked = field.options.iter().find(|option| value.as_str() == Some(&option.value));
            let value = picked.map_or(value, |option| option.label.clone().into());
            (if field.label.is_empty() { name } else { field.label.clone() }, value)
        });
        named.collect()
    }

    /// Saves what somebody has changed in a form without a button.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.live && self.values(cx).ok() != self.saved {
            self.send(window, cx);
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_told || self.is_sending {
            return;
        }
        cx.notify();
        let values = match self.values(cx) {
            Err(trouble) => return self.trouble = Some(trouble.into()),
            Ok(values) => values,
        };
        self.trouble = None;
        if self.form.live {
            self.saved = Some(values.clone());
            let done = self.form.done.clone();
            let _ = self.page.update(cx, |page, cx| page.press(&done, values, window, cx));
            return;
        }
        match self.form.done.clone() {
            Act::Run { action, with, confirm: None } => {
                let doing = Doing { action, with, values };
                if self.in_dialog { self.save(doing, window, cx) } else { self.add(doing, window, cx) }
            }
            done => {
                let tells = matches!(done, Act::Ask(_));
                let values = if tells { self.in_words(values) } else { values };
                let _ = self.page.update(cx, |page, cx| page.press(&done, values, window, cx));
                if self.in_dialog {
                    close_dialog(window, cx);
                } else if tells {
                    self.is_told = true;
                } else {
                    self.start_over(window, cx);
                }
            }
        }
    }

    /// The dialog stays until the hub has it, so that nothing that was typed is lost.
    fn save(&mut self, doing: Doing, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(answer) = self.page.update(cx, |page, cx| page.run(doing, cx)) else {
            return close_dialog(window, cx);
        };
        self.is_sending = true;
        let page = self.page.clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_sending = false;
                cx.notify();
                match outcome {
                    Ok(words) => {
                        close_dialog(window, cx);
                        if let Some(words) = words {
                            let _ = page.update(cx, |page, cx| page.say(words, Tone::Success, cx));
                        }
                    }
                    Err(trouble) => this.trouble = Some(trouble.words),
                }
            });
        })
        .detach();
    }

    /// The next one can be typed right away. If the hub does not take this one, it comes back.
    fn add(&mut self, doing: Doing, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(answer) = self.page.update(cx, |page, cx| page.run(doing, cx)) else { return };
        let filled = self.start_over(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                cx.notify();
                match outcome {
                    Ok(None) => {}
                    Ok(Some(words)) => {
                        let _ = this.page.update(cx, |page, cx| page.say(words, Tone::Success, cx));
                    }
                    Err(trouble) => {
                        this.trouble = Some(trouble.words);
                        if this.fields.len() == filled.len() && this.is_untouched(cx) {
                            this.fields = filled;
                            if let Some(focus) = this.focus(cx) {
                                window.focus(&focus, cx);
                            }
                        }
                    }
                }
            });
        })
        .detach();
    }

    fn field(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let field = &self.form.fields[index];
        let label = SharedString::from(field.label.clone());
        match &self.fields[index] {
            Entry::Line(input) => {
                let shown = hub_ui::Field::new(input, label.clone());
                let shown = if field.label.is_empty() { shown.bare().large() } else { shown };
                match field.kind {
                    FieldKind::Time => shown.icon(Icon::Clock),
                    _ if field.label.is_empty() && self.is_quick() => shown.icon(Icon::Add),
                    _ => shown,
                }
                .into_any_element()
            }
            Entry::Long(input) => LongField::new(input, label.clone()).into_any_element(),
            Entry::Date(state) => div().flex().w_full().child(DateField::new(state, label.clone())).into_any_element(),
            Entry::Choice(picked) => {
                // Without a button, nobody could go back to having chosen nothing.
                let can_clear = self.form.live && field.optional && picked.is_some();
                let none = can_clear.then(|| Picked::from("None"));
                let options = none.into_iter().chain(field.options.iter().map(|option| option.label.clone().into()));
                let pick = cx.listener(move |this, picked: &usize, window, cx| {
                    this.fields[index] = Entry::Choice(picked.checked_sub(usize::from(can_clear)));
                    this.changed(window, cx);
                    cx.notify();
                });
                let hint = field.placeholder.clone().unwrap_or_else(|| "Choose".into());
                let picked = picked.map(|picked| picked + usize::from(can_clear));
                let choice = Choice::new(("choice", index), options.collect(), picked)
                    .placeholder(hint)
                    .on_pick(move |index, window, cx| pick(&index, window, cx));
                if label.is_empty() { choice } else { choice.label(label.clone()) }.into_any_element()
            }
            Entry::Switch(on) => {
                let change = cx.listener(move |this, on: &bool, window, cx| {
                    this.fields[index] = Entry::Switch(*on);
                    this.changed(window, cx);
                    cx.notify();
                });
                let height = style.metrics.control_height + px(8.);
                div()
                    .flex()
                    .items_center()
                    .h(height)
                    .child(switch(("switch", index), label.clone(), *on, cx, move |on, window, cx| {
                        change(&on, window, cx)
                    }))
                    .into_any_element()
            }
        }
    }

    /// Just one line to add something, the way most lists begin, perhaps with something to pick beside it.
    fn is_quick(&self) -> bool {
        let is_plain = self.form.fields.iter().skip(1).all(|field| field.label.is_empty());
        let kinds =
            matches!(self.fields.as_slice(), [Entry::Line(_)] | [Entry::Line(_), Entry::Choice(_) | Entry::Date(_)]);
        !self.in_dialog && self.form.title.is_none() && is_plain && kinds
    }

    fn button(&self, cx: &mut Context<Self>) -> Button {
        let words = self.form.button.clone().unwrap_or_else(|| {
            if self.in_dialog {
                "Save"
            } else if matches!(self.form.done, Act::Ask(_)) {
                "Send"
            } else {
                "Add"
            }
            .into()
        });
        let words = if self.is_told { "Sent".into() } else { words };
        Button::new("done", words)
            .disabled(self.is_told)
            .busy(self.is_sending)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
    }
}

fn entry(field: &Field, window: &mut Window, cx: &mut Context<FormView>) -> Entry {
    let hint = field.placeholder.clone().unwrap_or_default();
    match field.kind {
        FieldKind::Text | FieldKind::Number | FieldKind::Time => {
            let hint = if hint.is_empty() && field.kind == FieldKind::Time { "18:30".into() } else { hint };
            let mut value = text_of(&field.value);
            if field.kind == FieldKind::Time {
                // The database adds seconds, which nobody wants to see.
                value = read_time(&value).map(|time| time.strftime("%H:%M").to_string()).unwrap_or_default();
            }
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value));
            cx.subscribe_in(&input, window, |this: &mut FormView, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } if !this.form.live => this.send(window, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.changed(window, cx),
                InputEvent::Change if this.trouble.take().is_some() => cx.notify(),
                _ => {}
            })
            .detach();
            Entry::Line(input)
        }
        FieldKind::Long => {
            let value = text_of(&field.value);
            let input = cx.new(|cx| TextareaState::new(window, cx).placeholder(hint).default_value(value));
            cx.subscribe_in(&input, window, |this: &mut FormView, _, event, window, cx| {
                if let InputEvent::Blur = event {
                    this.changed(window, cx);
                }
            })
            .detach();
            Entry::Long(input)
        }
        FieldKind::Date => {
            let state = date_state(false, window, cx);
            let value = text_of(&field.value);
            if let Ok(date) = value.chars().take(10).collect::<String>().parse::<Date>() {
                state.update(cx, |state, cx| state.set_date(date, window, cx));
            }
            cx.subscribe_in(&state, window, |this: &mut FormView, _, _: &DatePickerEvent, window, cx| {
                this.changed(window, cx);
            })
            .detach();
            Entry::Date(state)
        }
        FieldKind::Choice => {
            let value = text_of(&field.value);
            Entry::Choice(field.options.iter().position(|option| option.value == value))
        }
        FieldKind::Switch => Entry::Switch(field.value == Value::Bool(true)),
    }
}

fn read_time(text: &str) -> Option<Time> {
    let text = text.trim().replace('.', ":");
    let (hours, rest) = text.split_once(':').unwrap_or((&text, "0"));
    let minutes = rest.split(':').next()?;
    Time::new(hours.trim().parse().ok()?, minutes.trim().parse().ok()?, 0, 0).ok()
}

impl Render for FormView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let fields: Vec<AnyElement> = (0..self.fields.len()).map(|index| self.field(index, cx)).collect();
        let trouble = self.trouble.clone().map(|trouble| Notice::new(Tone::Caution, trouble));
        if self.in_dialog {
            let content = div().flex().flex_col().gap(px(16.)).py(px(4.)).children(fields);
            return div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(dialog_content(content, window, cx))
                .children(trouble)
                .child(dialog_buttons(
                    self.button(cx).primary(),
                    Button::new("no", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                    None,
                    cx,
                ))
                .into_any_element();
        }
        if self.is_quick() {
            let is_empty = match self.fields.first() {
                Some(Entry::Line(input)) => input.read(cx).value().trim().is_empty(),
                _ => true,
            };
            return div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .children(fields.into_iter().enumerate().map(|(index, field)| match index {
                            0 => div().flex_1().min_w_0().child(field),
                            _ => div().flex_none().w(px(170.)).child(field),
                        }))
                        .child(self.button(cx).large().disabled(is_empty)),
                )
                .children(trouble)
                .into_any_element();
        }
        if self.form.live {
            let fields = fields.into_iter().map(|field| div().flex_1().min_w(px(140.)).child(field));
            return div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(10.))
                .children(self.form.title.clone().map(|title| div().text_strong(&style).child(title)))
                .child(div().flex().flex_wrap().items_end().gap(px(14.)).children(fields))
                .children(trouble)
                .into_any_element();
        }
        Card::new()
            .children(self.form.title.clone().map(|title| div().text_strong(&style).child(title)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(14.))
                    .children(fields.into_iter().map(|field| div().flex_1().min_w(px(140.)).child(field)))
                    .child(self.button(cx).large()),
            )
            .children(trouble)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_the_way_people_write_them() {
        for (text, hour, minute) in [("18:30", 18, 30), ("8", 8, 0), ("7.05", 7, 5), ("18:30:00", 18, 30)] {
            assert_eq!(read_time(text), Some(Time::constant(hour, minute, 0, 0)), "{text}");
        }
        assert_eq!(read_time("soon"), None);
        assert_eq!(read_time("25:00"), None);
    }
}
