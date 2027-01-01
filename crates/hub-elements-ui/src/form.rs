//! Fields to fill in. What was typed stays when the screen changes around it.

use gpui_kit::component::{
    date_picker::{DatePickerEvent, DatePickerState},
    input::{Input, InputEvent, InputState, TextareaState},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AsyncWindowContext, Context, Entity, FocusHandle, Focusable, SharedString, Task, WeakEntity,
    Window, div, px,
};
use hub_app::{Account, online};
use hub_client::{
    Error,
    protocol::{
        Audience,
        attachments::ChangeAttachments,
        calendar::{ReadText, TaskRepeat, When},
        screens::{self, Act, Doing, Field, FieldKind, Form, Turns},
        search::Named,
    },
};
use hub_dates::{
    task::{self, ListWords},
    who::Doer,
};
use hub_repeat_ui::{RepeatChoice, RepeatEvent};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, DateField, FormGroup, Icon, LongField, Notice, Picked, StyledText, Tone,
    close_dialog, date_state, dialog_buttons, dialog_content, form_block, form_words, high, region, smooth, switch,
};
use hub_views::calendar::ahead::near;
use jiff::{
    ZonedDateTime,
    civil::{Date, DateTime, Time},
};
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    doers::doers,
    items::{LINE, LINE_TICK},
    live::{Live, OnWidget, Outcome, Trouble},
    own::{Attached, attached_to},
};

/// Where a form is.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Page,
    Dialog,
    /// Only one line, see [`FormView::fits_in_a_line`].
    Widget,
}

pub struct FormView {
    pub(crate) form: Form,
    place: Place,
    pub(crate) fields: Vec<Entry>,
    page: WeakEntity<Live>,
    trouble: Option<SharedString>,
    /// The hub has not answered yet.
    is_sending: bool,
    /// The AI has the answers. They stay to be seen, because the conversation goes on below.
    is_told: bool,
    /// What the hub knows already. Only for a form that is saved without a button.
    saved: Option<Map<String, Value>>,
    /// What the text of a field that [reads](Field::reads) says besides its title.
    pub(crate) understood: Option<Understood>,
    /// Which option would say where it goes, if it were not for what it is or who does it.
    pub(crate) moved_from: Option<String>,
    /// Somebody has chosen themselves where it goes.
    pub(crate) is_list_chosen: bool,
    /// What is attached to the thing that it is about, by the id of that.
    attached: Option<(Uuid, Box<dyn Attached>)>,
}

/// Such as "Water the plants every Saturday, me and Alice take turns".
#[derive(Default, PartialEq)]
pub(crate) struct Understood {
    /// What is left of it.
    title: String,
    day: Option<Date>,
    time: Option<Time>,
    repeat: Option<TaskRepeat>,
    /// The places of those who do it among the options.
    who: Vec<usize>,
    turns: Option<Turns>,
    /// The option for where it goes, because of what it is.
    pub(crate) list: Option<String>,
}

/// What was in a form, until the hub has it.
struct Filled {
    fields: Vec<Entry>,
    understood: Option<Understood>,
    moved_from: Option<String>,
    is_list_chosen: bool,
}

/// What somebody has put into a field.
pub(crate) enum Entry {
    Line(Entity<InputState>),
    Long(Entity<TextareaState>),
    Date(Entity<DatePickerState>),
    Choice(Option<usize>),
    Switch(bool),
    /// The places of those who are picked, in this order.
    People(Vec<usize>),
    Repeat(Entity<RepeatChoice>),
    Turns(Turns),
}

impl Entry {
    /// What is picked stays so when there is something else to choose from, as long as it is still there.
    fn among(self, old: &Field, new: &Field) -> Option<Self> {
        let place = |at: &usize| {
            let value = &old.options.get(*at)?.value;
            new.options.iter().position(|option| option.value == *value)
        };
        let is_same = old.name == new.name && old.kind == new.kind && old.value == new.value;
        match self {
            _ if !is_same => None,
            Self::Choice(Some(picked)) => place(&picked).map(|picked| Self::Choice(Some(picked))),
            Self::People(picked) => Some(Self::People(picked.iter().filter_map(place).collect())),
            _ => None,
        }
    }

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
    pub fn new(form: Form, place: Place, page: WeakEntity<Live>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            form,
            place,
            fields: Vec::new(),
            page,
            trouble: None,
            is_sending: false,
            is_told: false,
            saved: None,
            understood: None,
            attached: None,
            moved_from: None,
            is_list_chosen: false,
        };
        this.attached = this.form.attachments.filter(|_| this.is_saved_here()).and_then(|id| {
            let attached = attached_to(id, cx)?;
            Some((id, attached))
        });
        this.start(window, cx);
        this.saved = this.values(cx).ok();
        this
    }

    /// Whether the first field is all that somebody has to fill in, so that a widget can do without the others.
    pub fn fits_in_a_line(form: &Form) -> bool {
        let is_line = |field: &Field| matches!(field.kind, FieldKind::Text | FieldKind::Number | FieldKind::Time);
        let can_wait = |field: &Field| {
            field.optional
                || !field.value.is_null()
                || matches!(field.kind, FieldKind::Switch | FieldKind::People | FieldKind::Turns)
        };
        matches!(form.fields.as_slice(), [first, rest @ ..] if is_line(first) && rest.iter().all(can_wait))
    }

    /// Whether it stays until the hub has what was filled in.
    fn is_saved_here(&self) -> bool {
        self.place == Place::Dialog && matches!(self.form.done, Act::Run { confirm: None, .. })
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields = self.form.fields.iter().map(|field| entry(field, day_in(&self.form), window, cx)).collect();
    }

    /// The day in the form, if there is one.
    fn day(&self, cx: &App) -> Option<Date> {
        self.fields.iter().find_map(|entry| match entry {
            Entry::Date(state) => state.read(cx).date().start(),
            _ => None,
        })
    }

    /// Somebody chose another day, and what repeats goes along with it.
    fn follow_day(&self, cx: &mut Context<Self>) {
        let when = self.day(cx).map(|day| When::Days { first: day, last: day });
        for entry in &self.fields {
            if let Entry::Repeat(repeat) = entry {
                repeat.update(cx, |repeat, cx| repeat.follow(when.clone(), cx));
            }
        }
    }

    fn set_day(&self, day: Option<Date>, window: &mut Window, cx: &mut Context<Self>) {
        let dates = self.fields.iter().filter_map(|entry| match entry {
            Entry::Date(state) => Some(state.clone()),
            _ => None,
        });
        for state in dates.collect::<Vec<_>>() {
            let picked = day.map_or(gpui_kit::component::calendar::Date::Single(None), Into::into);
            state.update(cx, |state, cx| state.set_date(picked, window, cx));
        }
    }

    /// Puts what the text says about who and when into the fields for that. They are there to be seen, and to be changed.
    fn understand(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Entry::Line(input)) = self.fields.get(index) else { return };
        let of_kind = |kind: FieldKind| self.form.fields.iter().find(move |field| field.kind == kind);
        let people = of_kind(FieldKind::People).map(|field| doers(&field.options, cx)).unwrap_or_default();
        let lists = self.list().map(|list| self.form.fields[list].options.as_slice()).unwrap_or_default();
        let others = of_kind(FieldKind::People).and_then(|field| field.options.iter().find_map(|option| option.at));
        let (day, time) = (of_kind(FieldKind::Date).is_some(), of_kind(FieldKind::Time).is_some());
        let fields = Asks { day, time, others };
        let understood = understand(&input.read(cx).value(), ZonedDateTime::now().datetime(), fields, &people, lists);
        if understood == self.understood {
            return;
        }
        let before = std::mem::replace(&mut self.understood, understood).unwrap_or_default();
        let nothing = Understood::default();
        let known = self.understood.as_ref().unwrap_or(&nothing);
        // What it does not say, somebody may have chosen themselves.
        if (known.day, &known.repeat) != (before.day, &before.repeat) {
            let (day, repeat) = (known.day, known.repeat.clone());
            for entry in &self.fields {
                if let Entry::Repeat(choice) = entry {
                    choice.update(cx, |choice, cx| choice.say(repeat.clone(), day, window, cx));
                }
            }
            self.set_day(day, window, cx);
        }
        for (field, entry) in self.form.fields.iter().zip(&mut self.fields) {
            match entry {
                Entry::Line(input) if field.kind == FieldKind::Time && known.time != before.time => {
                    let words = known.time.map(|time| region().time(time)).unwrap_or_default();
                    input.update(cx, |input, cx| input.set_value(words, window, cx));
                }
                Entry::People(picked) if known.who != before.who => *picked = known.who.clone(),
                Entry::Turns(turns) if known.turns != before.turns => {
                    *turns = known.turns.unwrap_or_else(|| turns_in(field));
                }
                _ => {}
            }
        }
        self.belong();
        cx.notify();
    }

    /// Ready for the next one. In a quick form, what was picked is often the same again, such as whom things are for.
    ///
    /// Gives back what was filled in.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Filled {
        let is_quick = self.is_quick();
        // Only this one belonged somewhere else.
        let moved = self.moved_from.as_ref().and_then(|_| self.list());
        let next = self.form.fields.iter().zip(&self.fields).enumerate().map(|(index, (field, old))| match old {
            Entry::Choice(_) if moved == Some(index) => Entry::Choice(option_of(field, self.moved_from.as_deref())),
            Entry::Choice(picked) if is_quick => Entry::Choice(*picked),
            _ => entry(field, day_in(&self.form), window, cx),
        });
        let next = next.collect();
        // The hands are still on the keyboard.
        let filled = Filled {
            fields: std::mem::replace(&mut self.fields, next),
            understood: self.understood.take(),
            moved_from: self.moved_from.take(),
            is_list_chosen: std::mem::take(&mut self.is_list_chosen),
        };
        if let Some(focus) = self.focus(cx) {
            window.focus(&focus, cx);
        }
        filled
    }

    /// Whether nobody has typed anything since it started.
    pub fn is_untouched(&self, cx: &App) -> bool {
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
                if let Some((_, entry)) = same.and_then(Option::take) {
                    return entry;
                }
                let same = before.iter_mut().find(|old| old.as_ref().is_some_and(|(old, _)| old.name == field.name));
                let kept = same.and_then(Option::take).and_then(|(old, entry)| entry.among(&old, field));
                kept.unwrap_or_else(|| entry(field, day_in(form), window, cx))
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
                            let time = read_time(&text)
                                .ok_or_else(|| format!("{name}: enter a time, such as {}", region().time(EVENING)))?;
                            time.strftime("%H:%M").to_string().into()
                        }
                        _ => match &self.understood {
                            Some(known) if field.reads => known.title.clone().into(),
                            _ => text.into(),
                        },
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
                Entry::People(picked) => {
                    let picked = picked.iter().filter_map(|index| field.options.get(*index));
                    picked.map(|option| Value::from(option.value.clone())).collect()
                }
                Entry::Repeat(repeat) => {
                    let repeat = repeat.read(cx).value();
                    repeat.and_then(|repeat| serde_json::to_value(repeat).ok()).unwrap_or_default()
                }
                Entry::Turns(turns) => serde_json::to_value(turns).unwrap_or_default(),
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
            let label = |value: Value| {
                let picked = field.options.iter().find(|option| value.as_str() == Some(&option.value));
                picked.map_or(value, |option| option.label.clone().into())
            };
            let value = match value {
                Value::Array(picked) => picked.into_iter().map(label).collect(),
                other => label(other),
            };
            (if field.label.is_empty() { name } else { field.label.clone() }, value)
        });
        named.collect()
    }

    /// What the button does. The form has said already who sees what they enter, so nobody asks them that again.
    fn done(&self) -> Act {
        let mut done = self.form.done.clone();
        if let Act::Run { shares, at, .. } = &mut done {
            *shares = None;
            *at = self.place().unwrap_or(*at);
        }
        done
    }

    /// Where it is saved, if that is something to choose in the form, such as the list that a task goes on.
    fn place(&self) -> Option<Option<Audience>> {
        self.form.fields.iter().zip(&self.fields).find_map(|(field, entry)| {
            let Entry::Choice(picked) = entry else { return None };
            field.options.iter().any(|option| option.at.is_some()).then_some(())?;
            Some(field.options.get((*picked)?)?.at)
        })
    }

    /// Who sees what they enter, for an element that saves it where not only they can see it.
    fn shares(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let Act::Run { shares: Some(shares), .. } = &self.form.done else { return None };
        self.page.upgrade().filter(|page| page.read(cx).asks(shares))?;
        let style = cx.style();
        let c = style.colors.text_secondary;
        let icon = Icon::People.size(px(16.)).flex_none().text_color(c);
        let words = div().flex_1().min_w_0().text_note(&style).text_color(c).child(shares.what.clone());
        Some(div().flex().items_start().gap(px(8.)).child(icon).child(words))
    }

    /// Saves what somebody has changed in a form without a button.
    pub(crate) fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            Err(trouble) => return self.say_trouble(trouble.into(), cx),
            Ok(values) => values,
        };
        self.trouble = None;
        let done = self.done();
        if self.form.live {
            self.saved = Some(values.clone());
            let _ = self.page.update(cx, |page, cx| page.press(&done, values, window, cx));
            return;
        }
        match done {
            Act::Run { action, with, confirm: None, of, shares: None, at } => {
                let doing = Doing { action, with, values, of, at };
                match self.place {
                    Place::Dialog => self.save(doing, window, cx),
                    Place::Page | Place::Widget => self.add(doing, window, cx),
                }
            }
            done => {
                let tells = matches!(done, Act::Ask(_));
                let values = if tells { self.in_words(values) } else { values };
                let _ = self.page.update(cx, |page, cx| page.press(&done, values, window, cx));
                if self.place == Place::Dialog {
                    close_dialog(window, cx);
                } else if tells {
                    self.is_told = true;
                } else {
                    self.start_over(window, cx);
                }
            }
        }
    }

    fn say_trouble(&mut self, words: SharedString, cx: &mut Context<Self>) {
        // In a widget there is no room for it below the field.
        match self.place {
            Place::Widget => _ = self.page.update(cx, |page, cx| page.say(words, Tone::Critical, cx)),
            Place::Page | Place::Dialog => self.trouble = Some(words),
        }
    }

    /// The dialog stays until the hub has it, so that nothing that was typed is lost.
    fn save(&mut self, doing: Doing, window: &mut Window, cx: &mut Context<Self>) {
        self.is_sending = true;
        let page = self.page.clone();
        // If something can't be uploaded, nothing is saved yet, and they can leave it out.
        let uploaded = self.attached.as_ref().map(|(id, attached)| (*id, attached.upload(cx)));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = save_all(&page, doing, uploaded, cx).await;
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
                    Err(trouble) => this.trouble = trouble.is_news(),
                }
            });
        })
        .detach();
    }

    /// The next one can be typed right away. If the hub does not take this one, it comes back.
    fn add(&mut self, doing: Doing, window: &mut Window, cx: &mut Context<Self>) {
        let answer = self.page.update(cx, |page, cx| {
            page.adds();
            page.run(doing, window, cx)
        });
        let Ok(answer) = answer else { return };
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
                        if let Some(words) = trouble.is_news() {
                            this.say_trouble(words, cx);
                        }
                        if this.fields.len() == filled.fields.len() && this.is_untouched(cx) {
                            this.fields = filled.fields;
                            this.understood = filled.understood;
                            (this.moved_from, this.is_list_chosen) = (filled.moved_from, filled.is_list_chosen);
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
            Entry::Date(state) => {
                let shown = DateField::new(state, label.clone());
                let without = field.placeholder.clone().unwrap_or_else(|| "None".into());
                let shown = if field.optional { shown.optional(without) } else { shown };
                div().flex().w_full().child(shown).into_any_element()
            }
            Entry::People(_) if self.is_quick() => self.people_in_a_line(index, cx),
            Entry::People(_) => {
                let people = self.chips(index, label, cx);
                let Some(hint) = field.placeholder.clone() else { return people.into_any_element() };
                if self.has_rows() {
                    return div().w_full().child(people).child(form_words(hint, cx)).into_any_element();
                }
                let hint = div().text_caption(&style).child(hint);
                div().flex().flex_col().gap(px(6.)).child(people).child(hint).into_any_element()
            }
            Entry::Turns(_) => self.turns_row(index, cx),
            Entry::Repeat(repeat) => repeat.clone().into_any_element(),
            Entry::Choice(picked) => {
                // Without a button, nobody could go back to having chosen nothing.
                let can_clear = self.form.live && field.optional && picked.is_some();
                let none = can_clear.then(|| Picked::from("None"));
                let options = none.into_iter().chain(field.options.iter().map(|option| option.label.clone().into()));
                let pick = cx.listener(move |this, picked: &usize, window, cx| {
                    this.fields[index] = Entry::Choice(picked.checked_sub(usize::from(can_clear)));
                    this.chose_list(index);
                    this.changed(window, cx);
                    cx.notify();
                });
                let hint = field.placeholder.clone().unwrap_or_else(|| "Choose".into());
                let picked = picked.map(|picked| picked + usize::from(can_clear));
                let choice = Choice::new(("choice", index), options.collect(), picked)
                    .placeholder(hint)
                    .on_pick(move |index, window, cx| pick(&index, window, cx));
                match label.is_empty() {
                    true if self.has_rows() => form_block().child(choice.in_form()).into_any_element(),
                    true => choice.in_form().into_any_element(),
                    false => choice.label(label.clone()).into_any_element(),
                }
            }
            Entry::Switch(on) => {
                let change = cx.listener(move |this, on: &bool, window, cx| {
                    this.fields[index] = Entry::Switch(*on);
                    this.changed(window, cx);
                    cx.notify();
                });
                let change = move |on, window: &mut Window, cx: &mut App| change(&on, window, cx);
                let shown = switch(("switch", index), label.clone(), *on, cx, change);
                if self.has_rows() {
                    return shown.into_any_element();
                }
                let height = style.metrics.control_height + px(8.);
                div().flex().items_center().h(height).child(shown).into_any_element()
            }
        }
    }

    /// Just one line to add something, the way most lists begin, perhaps with something to pick beside it.
    fn is_quick(&self) -> bool {
        let is_small = |field: &Field| {
            let is_large =
                matches!(field.kind, FieldKind::Text | FieldKind::Number | FieldKind::Long | FieldKind::Switch);
            field.label.is_empty() && !is_large
        };
        let fields = match self.form.fields.as_slice() {
            [first, rest @ ..] => {
                matches!(first.kind, FieldKind::Text | FieldKind::Number | FieldKind::Time) && rest.iter().all(is_small)
            }
            [] => false,
        };
        self.place != Place::Dialog && self.form.title.is_none() && fields
    }

    /// Whether a quick form has room for this. How several people share something is chosen together with who they are,
    /// and a time is always on some day.
    fn is_in_a_line(&self, index: usize, window: &Window, cx: &App) -> bool {
        match &self.fields[index] {
            Entry::Turns(_) => false,
            Entry::Line(input) if index > 0 => {
                let input = input.read(cx);
                self.day(cx).is_some() || !input.value().is_empty() || input.focus_handle(cx).is_focused(window)
            }
            _ => true,
        }
    }

    /// Whether the fields are rows below each other, as in the settings. A few beside each other are for adding something.
    fn has_rows(&self) -> bool {
        !self.is_quick()
            && self.fields.len() > 1
            && (self.place == Place::Dialog || self.form.live || self.fields.len() > 3)
    }

    /// Which field this is, if it reads what it says.
    fn reader(&self, input: &Entity<InputState>) -> Option<usize> {
        let mut all = self.form.fields.iter().zip(&self.fields);
        all.position(|(field, entry)| field.reads && matches!(entry, Entry::Line(line) if line == input))
    }

    fn button(&self, cx: &mut Context<Self>) -> Button {
        let words = self.form.button.clone().unwrap_or_else(|| {
            if self.place == Place::Dialog {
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

/// Saves what was filled in, and then what is attached: the thing may only be there after the first.
async fn save_all(
    page: &WeakEntity<Live>,
    doing: Doing,
    uploaded: Option<(Uuid, Task<Result<ChangeAttachments, Error>>)>,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    let attached = match uploaded {
        Some((id, uploaded)) => match uploaded.await {
            Ok(change) => (!change.is_empty()).then_some((id, change)),
            Err(error) => {
                return Err(cx.update(|_, cx| Trouble::of(&error, cx)).unwrap_or_else(|_| Trouble::canceled()));
            }
        },
        None => None,
    };
    let Ok(answer) = page.update_in(cx, |page, window, cx| page.run(doing, window, cx)) else { return Ok(None) };
    let words = answer.await?;
    let Some((id, change)) = attached else { return Ok(words) };
    let saved = cx.update(|_, cx| {
        let session = Account::session(cx);
        online(cx, async move { session.change_attachments(&Named::thing(id), &change).await })
    });
    match saved {
        Ok(saved) => match saved.await {
            Ok(_) => Ok(words),
            Err(error) => Err(cx.update(|_, cx| Trouble::of(&error, cx)).unwrap_or_else(|_| Trouble::canceled())),
        },
        Err(_) => Ok(words),
    }
}

/// The day that a form begins with.
fn day_in(form: &Form) -> Option<Date> {
    let field = form.fields.iter().find(|field| field.kind == FieldKind::Date)?;
    read_day(&field.value)
}

/// The database can add a time.
fn read_day(value: &Value) -> Option<Date> {
    text_of(value).get(..10)?.parse().ok()
}

/// `day` is the one in the same form, on which something begins that repeats.
fn entry(field: &Field, day: Option<Date>, window: &mut Window, cx: &mut Context<FormView>) -> Entry {
    let hint = field.placeholder.clone().unwrap_or_else(|| {
        let words = match field.optional {
            _ if field.label.is_empty() => "",
            true => "Optional",
            false => "Required",
        };
        words.into()
    });
    match field.kind {
        FieldKind::Text | FieldKind::Number | FieldKind::Time => {
            let mut value = text_of(&field.value);
            let mut hint = hint;
            if field.kind == FieldKind::Time {
                value = read_time(&value).map(|time| region().time(time)).unwrap_or_default();
                if field.placeholder.is_none() {
                    hint = if field.label.is_empty() { "Time".into() } else { region().time(EVENING) };
                }
            }
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value));
            cx.subscribe_in(&input, window, |this: &mut FormView, input, event, window, cx| match event {
                InputEvent::PressEnter { .. } if !this.form.live => this.send(window, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.changed(window, cx),
                InputEvent::Change => {
                    if let Some(index) = this.reader(input) {
                        this.understand(index, window, cx);
                    }
                    if this.trouble.take().is_some() {
                        cx.notify();
                    }
                }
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
            if let Some(date) = read_day(&field.value) {
                state.update(cx, |state, cx| state.set_date(date, window, cx));
            }
            cx.subscribe_in(&state, window, |this: &mut FormView, _, _: &DatePickerEvent, window, cx| {
                this.follow_day(cx);
                this.changed(window, cx);
            })
            .detach();
            Entry::Date(state)
        }
        FieldKind::Choice => Entry::Choice(option_of(field, Some(&text_of(&field.value)))),
        FieldKind::Switch => Entry::Switch(field.value == Value::Bool(true)),
        FieldKind::People => {
            let known = |id: &Value| field.options.iter().position(|option| Some(&*option.value) == id.as_str());
            Entry::People(field.value.as_array().into_iter().flatten().filter_map(known).collect())
        }
        FieldKind::Turns => Entry::Turns(turns_in(field)),
        FieldKind::Repeat => {
            let value = TaskRepeat::deserialize(&field.value).ok();
            let is_slim = field.label.is_empty();
            let choice = cx.new(|cx| {
                let choice = match field.after_done {
                    true => RepeatChoice::for_task(value, day, window, cx),
                    false => {
                        let day = day.unwrap_or_else(|| ZonedDateTime::now().date());
                        let when = When::Days { first: day, last: day };
                        RepeatChoice::new(value.map(|value| value.repeat), when, window, cx)
                    }
                };
                if is_slim { choice.slim() } else { choice }
            });
            cx.subscribe_in(&choice, window, |this: &mut FormView, _, event, window, cx| {
                // What repeats begins on some day, which is there to be seen.
                if let RepeatEvent::StartsOn(day) = event {
                    this.set_day(*day, window, cx);
                }
                this.changed(window, cx);
                cx.notify();
            })
            .detach();
            Entry::Repeat(choice)
        }
    }
}

/// The place of the option with this value.
fn option_of(field: &Field, value: Option<&str>) -> Option<usize> {
    field.options.iter().position(|option| Some(&*option.value) == value)
}

fn turns_in(field: &Field) -> Turns {
    Turns::deserialize(&field.value).unwrap_or_default()
}

/// Which fields a form has for what a sentence can say.
#[derive(Clone, Copy)]
struct Asks {
    day: bool,
    time: bool,
    /// Where the others who can do it see it, if they don't see everything here.
    others: Option<Audience>,
}

/// What an option knows about the list that it stands for.
fn words_of(list: &screens::Choice, others: Option<Audience>) -> ListWords<'_> {
    let screens::Choice { label, words, tasks, at, .. } = list;
    ListWords { name: label, words, tasks, is_private: others.is_some() && *at != others }
}

/// What a sentence says about who and when, and on which of the `lists` it belongs, as far as there are fields for that.
fn understand(
    text: &str,
    now: DateTime,
    fields: Asks,
    people: &[Doer],
    lists: &[screens::Choice],
) -> Option<Understood> {
    let typed =
        ReadText { text: text.to_owned(), now, time_zone: hub_client::time_zone(), clock_24: region().clock_24 };
    let words: Vec<_> = lists.iter().map(|list| words_of(list, fields.others)).collect();
    let known = task::read(&typed, people, &words);
    // Without a field for the day it stays part of what it is called.
    let is_whole = known.title.is_empty() || known.day.is_some() && !fields.day;
    let says_nothing = known.title == text.trim() && known.list.is_none();
    if is_whole || says_nothing {
        return None;
    }
    let title = match known.time.filter(|_| !fields.time) {
        Some(time) => format!("{}, {}", known.title, region().time(time)),
        None => known.title,
    };
    Some(Understood {
        title,
        day: known.day,
        time: known.time,
        repeat: known.repeat,
        who: known.who,
        turns: known.turns,
        list: known.list.map(|at| lists[at].value.clone()),
    })
}

/// A time that shows how to write one.
const EVENING: Time = Time::constant(18, 30, 0, 0);

/// Such as `18:30`, `7.05`, `8` and `6:30 pm`.
fn read_time(text: &str) -> Option<Time> {
    let text = text.trim().to_lowercase().replace('.', ":").replace("a:m:", "am").replace("p:m:", "pm");
    let half = [("am", 0), ("pm", 12)];
    let half = half.into_iter().find_map(|(name, hours)| Some((text.strip_suffix(name)?.trim_end(), hours)));
    let (clock, later) = half.map_or((text.as_str(), None), |(clock, hours)| (clock, Some(hours)));
    let (hour, rest) = clock.split_once(':').unwrap_or((clock, "0"));
    let hour: i8 = hour.trim().parse().ok()?;
    let hour = match later {
        None => hour,
        Some(later) => (1..=12).contains(&hour).then_some(hour % 12 + later)?,
    };
    let minutes = rest.split(':').next()?;
    Time::new(hour, minutes.trim().parse().ok()?, 0, 0).ok()
}

impl FormView {
    /// The first field, as the last row of a list, with what it understood at the end.
    fn in_a_line(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (Some(field), Some(Entry::Line(input))) = (self.form.fields.first(), self.fields.first()) else {
            return div().into_any_element();
        };
        let label = if field.label.is_empty() { &field.placeholder.clone().unwrap_or_default() } else { &field.label };
        let input = Input::new(input)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label(label.clone())
            .px(px(0.))
            .py(px(0.))
            .text_color(c.text)
            .letters(style.metrics.body);
        let page = self.page.upgrade();
        let is_narrow = page.is_some_and(|page| page.read(cx).widget().is_some_and(OnWidget::is_narrow));
        let said = self.said_in_a_line(is_narrow, cx);
        let when = self.understood.as_ref().and_then(|known| Some((known, known.day?))).map(|(known, day)| {
            let repeats = known.repeat.as_ref().map(|_| Icon::Repeat.size(px(12.)).text_color(c.accent_text));
            let day = near(day, ZonedDateTime::now().date());
            let day = known.time.map_or(day.clone(), |time| format!("{day} at {}", region().time(time)));
            // Next to a word, there would be no room left for what somebody types.
            let words = match is_narrow {
                true => {
                    repeats.is_none().then(|| Icon::Calendar.size(px(13.)).text_color(c.accent_text).into_any_element())
                }
                false => Some(div().text_caption(&style).text_color(c.accent_text).child(day).into_any_element()),
            };
            div().flex().flex_none().items_center().gap(px(4.)).children(repeats).children(words)
        });
        div()
            .flex()
            .items_center()
            .w_full()
            .h(high(LINE))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .size(LINE_TICK)
                    .items_center()
                    .justify_center()
                    .child(Icon::Add.size(px(15.)).text_color(c.text_tertiary)),
            )
            .child(div().flex_1().min_w_0().child(input))
            .children(said)
            .children(when)
            .into_any_element()
    }
}

impl Render for FormView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.place == Place::Widget {
            return self.in_a_line(cx);
        }
        let style = cx.style();
        let fields: Vec<AnyElement> = (0..self.fields.len()).map(|index| self.field(index, cx)).collect();
        let trouble = self.trouble.clone().map(|trouble| Notice::new(Tone::Caution, trouble));
        let shares = self.shares(cx);
        let attached = self.attached.as_ref().map(|(_, attached)| attached.view());
        if self.place == Place::Dialog {
            let content = match self.has_rows() {
                true => FormGroup::new().children(fields).children(attached).into_any_element(),
                false => div().py(px(4.)).children(fields).children(attached).into_any_element(),
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(dialog_content(content, window, cx))
                .children(shares)
                .children(trouble)
                .child(dialog_buttons(
                    self.button(cx).primary(),
                    Button::cancel("no").on_click(|_, window, cx| close_dialog(window, cx)),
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
            let repeats = self.fields.iter().find_map(|entry| match entry {
                Entry::Repeat(repeat) => repeat.read(cx).in_a_line(!self.says_days(cx), &style),
                _ => None,
            });
            let doing = self.doing_in_a_line(cx);
            let fields = fields.into_iter().zip(&self.fields).enumerate();
            let fields = fields.filter(|(index, _)| self.is_in_a_line(*index, window, cx));
            // What each needs to be read. A day and where it goes take more room than a word or two, and a time takes the
            // least.
            let share = |entry: &Entry| match entry {
                Entry::Date(_) => 136.,
                Entry::Choice(_) => 142.,
                Entry::Line(_) => 84.,
                _ => 112.,
            };
            let mut fields = fields.map(|(_, (field, entry))| (field, share(entry))).collect::<Vec<_>>().into_iter();
            let name = fields.next().map(|(name, _)| name);
            let has_more = fields.len() > 0;
            // The others share a line as long as they can be read. Then the last one goes below, with the button.
            let part = |share: f32| div().flex_1().flex_grow(share).flex_basis(px(share)).min_w_0();
            let button = self.button(cx).large();
            let last = fields.next_back();
            let others = div()
                .flex()
                .flex_wrap()
                .w_full()
                .items_center()
                .gap(px(10.))
                .children(fields.map(|(field, share)| part(share).child(field)))
                .child(match last {
                    Some((field, share)) => part(share)
                        .flex_basis(px(share + 80.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().child(field))
                        .child(button),
                    None => div().child(button),
                });
            // What is on the list comes first, so there is only a line until somebody writes something into it.
            let (beside, below) = match has_more {
                _ if is_empty => (None, None),
                true => (None, Some(others)),
                false => (Some(others.w_auto().flex_none()), None),
            };
            let more = below.map(|below| {
                let more = div().flex().flex_col().gap(px(8.)).pt(px(8.)).child(below);
                more.children(repeats).children(doing).children(shares)
            });
            let trouble = trouble.map(|trouble| div().pt(px(8.)).child(trouble));
            return div()
                .flex()
                .flex_col()
                .w_full()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .children(name.map(|name| div().flex_1().min_w_0().child(name)))
                        .children(beside),
                )
                .child(smooth("more").children(more))
                .child(smooth("trouble").children(trouble))
                .into_any_element();
        }
        if self.has_rows() {
            let title = self.form.title.clone();
            let rows = FormGroup::new().children(fields).when_some(title, |this, title| this.title(title));
            let button = (!self.form.live).then(|| div().flex().justify_end().child(self.button(cx)));
            return div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(10.))
                .child(rows)
                .children(shares)
                .children(trouble)
                .children(button)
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
                .children(shares)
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
            .children(shares)
            .children(trouble)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: DateTime = DateTime::constant(2026, 12, 25, 10, 0, 0, 0);
    const ALL: Asks = Asks { day: true, time: true, others: Some(Audience::Home) };

    #[test]
    fn a_task_can_say_when_it_is() {
        let read = |text, fields| {
            let known = understand(text, NOW, fields, &[], &[])?;
            Some((known.title, known.day.map(|day| day.to_string()), known.time.map(|time| time.to_string())))
        };
        let words = |title: &str, day: &str, time: Option<&str>| {
            Some((title.to_owned(), Some(day.to_owned()), time.map(ToOwned::to_owned)))
        };
        assert_eq!(read("Water the plants every Saturday", ALL), words("Water the plants", "2026-12-26", None));
        let call = "Remind me tomorrow at 9 to call grandma";
        assert_eq!(read(call, ALL), words("Call grandma", "2026-12-26", Some("09:00:00")));
        // What has no field stays part of what it is called.
        let known = read(call, Asks { time: false, ..ALL }).map(|(title, ..)| title);
        assert_eq!(known, Some(format!("Call grandma, {}", region().time(Time::constant(9, 0, 0, 0)))));
        assert_eq!(read(call, Asks { day: false, time: false, ..ALL }), None);
        for plain in ["", "Fix the bike", "Buy Easter eggs", "every Saturday", "5 light bulbs"] {
            assert_eq!(read(plain, ALL), None, "{plain}");
        }
    }

    #[test]
    fn it_can_say_who_does_it_and_where_it_goes() {
        let family = [Doer { name: "Bob Berg", is_me: true }, Doer { name: "Alice Berg", is_me: false }];
        let lists = serde_json::json!([
            { "value": "tasks", "label": "Tasks", "tasks": ["water the plants"] },
            { "value": "shopping", "label": "Shopping", "words": ["buy ", "milk"] },
        ]);
        let lists: Vec<screens::Choice> = serde_json::from_value(lists).unwrap();
        let read = |text| understand(text, NOW, ALL, &family, &lists);
        let known = read("Clean the bathroom every Sunday, me and Alice take turns").unwrap();
        assert_eq!((&*known.title, &*known.who, known.turns), ("Clean the bathroom", &[0, 1][..], Some(Turns::Fair)));
        assert_eq!(known.day, Some(jiff::civil::date(2026, 12, 27)));
        assert!(known.repeat.is_some_and(|repeat| !repeat.after_done));
        let known = read("Alice has to empty the dishwasher").unwrap();
        assert_eq!((&*known.title, &*known.who, known.day), ("Empty the dishwasher", &[1][..], None));
        assert_eq!(read("buy milk").and_then(|known| known.list).as_deref(), Some("shopping"));
        assert!(read("Buy a present for Alice").is_none());
        // The list that had it before.
        let list = |text| read(text).and_then(|known| known.list);
        assert_eq!(list("Water the plants").as_deref(), Some("tasks"));
        assert_eq!(list("Alice waters the plants"), None);
    }

    #[test]
    fn times_are_read_the_way_people_write_them() {
        for (text, hour, minute) in [
            ("18:30", 18, 30),
            ("8", 8, 0),
            ("7.05", 7, 5),
            ("18:30:00", 18, 30),
            ("6:30 PM", 18, 30),
            ("12 a.m.", 0, 0),
            ("12pm", 12, 0),
        ] {
            assert_eq!(read_time(text), Some(Time::constant(hour, minute, 0, 0)), "{text}");
        }
        assert_eq!(read_time("soon"), None);
        assert_eq!(read_time("25:00"), None);
        assert_eq!(read_time("18 pm"), None);
    }
}
