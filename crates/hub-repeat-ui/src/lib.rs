//! Choosing how something repeats, the same way for an event and for a task.
//!
//! - [`RepeatChoice`] is the field: the usual repeats of its day, and what the chosen one does.
//! - `custom` is the window for all others.
//! - [`special`] lists the feasts, moon phases and other days that move around.

mod custom;
pub mod special;

use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Focusable, WeakEntity, Window, div, px};
use hub_app::{Account, Loaded};
use hub_client::protocol::calendar::{Repeat, SpecialDay, TaskRepeat, When};
use hub_ui::{
    Asked, Button, Choice, DateField, Field, FormGroup, Icon, Kind, Picked, Style, StyledText, close_dialog,
    date_state, dialog_buttons, form_row, form_words, open_dialog, smooth, switch,
};
use hub_views::calendar::repeats::{Custom, Preview, Repeats, Usual};
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};

/// What has changed, for the form it is part of.
pub enum RepeatEvent {
    Changed,
    /// It cannot begin on a day that it does not happen on, so it begins here.
    StartsOn(Date),
    /// Somebody chose this day from the catalogue.
    Special(Box<SpecialDay>),
}

/// The field for how something repeats, or that it does not.
pub struct RepeatChoice {
    repeats: Repeats,
    end: Entity<DatePickerState>,
    /// Where the field for the last day has to go at the next chance, because only its own window can do that.
    end_moves: bool,
    is_task: bool,
    is_slim: bool,
}

impl EventEmitter<RepeatEvent> for RepeatChoice {}

impl RepeatChoice {
    /// For an event.
    pub fn new(repeat: Option<Repeat>, when: When, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::make(Repeats::of_event(repeat, when, TimeZone::system()), false, window, cx)
    }

    /// For a task, which can also be due again some time after it was done.
    pub fn for_task(repeat: Option<TaskRepeat>, due: Date, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::make(Repeats::of_task(repeat, due, TimeZone::system()), true, window, cx)
    }

    fn make(repeats: Repeats, is_task: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let end = date_state(false, window, cx);
        cx.subscribe(&end, |this, end, _: &DatePickerEvent, cx| {
            let day = end.read(cx).date_time().start().map(|at| at.date());
            if this.repeats.ends().is_some() && day.is_some() && day != this.repeats.ends() {
                this.change(|repeats| repeats.end(day), cx);
            }
        })
        .detach();
        Self { repeats, end, end_moves: true, is_task, is_slim: false }
    }

    /// Just the list to choose from, for a form in one line. What it does is for the form to show, see
    /// [`in_a_line`](Self::in_a_line).
    pub fn slim(mut self) -> Self {
        self.is_slim = true;
        self
    }

    /// The first day.
    pub fn starts(&self) -> Date {
        self.repeats.starts()
    }

    pub fn value(&self) -> Option<TaskRepeat> {
        self.repeats.value()
    }

    /// Sets it from outside, such as from a sentence.
    pub fn set(&mut self, repeat: Option<TaskRepeat>, cx: &mut Context<Self>) {
        self.end_moves = true;
        self.change(|repeats| repeats.set(repeat), cx);
    }

    /// It begins at another time now, and the repeat goes along.
    pub fn follow(&mut self, when: When, cx: &mut Context<Self>) {
        let starts_on = self.repeats.follow(when);
        cx.notify();
        if let Some(day) = starts_on {
            cx.emit(RepeatEvent::StartsOn(day));
        }
    }

    /// Somebody chose something else. `change` says on which day it begins, if that is another one now.
    fn change(&mut self, change: impl FnOnce(&mut Repeats) -> Option<Date>, cx: &mut Context<Self>) {
        if let Some(day) = change(&mut self.repeats) {
            cx.emit(RepeatEvent::StartsOn(day));
        }
        cx.emit(RepeatEvent::Changed);
        cx.notify();
    }

    /// What it does, in one line under a form.
    pub fn in_a_line(&self, style: &Style) -> Option<AnyElement> {
        let preview = self.repeats.preview()?;
        let days = (!self.repeats.is_after_done()).then(|| format!("   ·   Next: {}", preview.next_days(today())));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(4.))
                .text_caption(style)
                .child(Icon::Repeat.size(px(14.)).text_color(style.colors.accent_text))
                .child(div().flex_none().text_color(style.colors.accent_text).child(preview.words.clone()))
                .children(days.map(|days| div().flex_1().min_w_0().truncate().child(days)))
                .into_any_element(),
        )
    }

    fn pick_special(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choice = cx.entity().downgrade();
        let make = |window: &mut Window, cx: &mut gpui_kit::App| {
            let picker = cx.new(|cx| SpecialPicker::new(choice, window, cx));
            let focus = picker.read(cx).search.focus_handle(cx);
            Asked::focused(picker, focus)
        };
        open_dialog("Holiday or moon phase", px(480.), make, window, cx);
    }

    fn customize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (choice, now) = (cx.entity().downgrade(), Custom::new(&self.repeats));
        let make = move |window: &mut Window, cx: &mut gpui_kit::App| {
            cx.new(|cx| custom::CustomRepeat::new(choice, now, window, cx))
        };
        open_dialog("Custom repeat", px(480.), make, window, cx);
    }

    fn choice(&self, cx: &mut Context<Self>) -> Choice {
        let usual = self.repeats.usual();
        let mut options: Vec<Picked> = vec!["Does not repeat".into()];
        for (at, Usual { name, repeat }) in usual.iter().enumerate() {
            let option = Picked::from(name.clone());
            let is_first = at == 0 || usual[at - 1].repeat.after_done != repeat.after_done;
            options.push(match (self.is_task && is_first, repeat.after_done) {
                (true, false) => option.heading("On a schedule").divided(),
                (true, true) => option.heading("After completion").divided(),
                _ => option,
            });
        }
        let more = options.len();
        options.push(Picked::from("Repeat on a holiday or moon phase").divided());
        options.push("Custom".into());
        let selected = match self.repeats.repeat() {
            // In one line the field itself has to say what it is for.
            None => (!self.is_slim).then_some(0),
            Some(_) => self.repeats.which(&usual).map(|at| at + 1).or_else(|| {
                let words = self.repeats.preview().map_or("Custom".into(), |preview| preview.words.clone());
                options.push(Picked::from(words).divided());
                Some(options.len() - 1)
            }),
        };
        let pick = cx.listener(move |this, index: &usize, window, cx| match *index {
            0 => this.set(None, cx),
            index if index < more => this.change(|repeats| repeats.choose(usual[index - 1].repeat.clone()), cx),
            index if index == more => this.pick_special(window, cx),
            // What was made there is changed there.
            _ => this.customize(window, cx),
        });
        Choice::new("repeat", options, selected)
            .in_form()
            .placeholder("Repeat")
            .on_pick(move |index, window, cx| pick(&index, window, cx))
    }

    fn shifts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let step = |id, name: &'static str, icon, by: i32| {
            Button::icon_only(id, icon, name)
                .kind(Kind::Standard)
                .on_click(cx.listener(move |this, _, _, cx| this.change(|repeats| repeats.shift(by), cx)))
        };
        self.repeats.is_special().then(|| {
            let steps = div()
                .flex()
                .gap(px(8.))
                .child(step("earlier", "One day earlier", Icon::ChevronLeft, -1))
                .child(step("later", "One day later", Icon::ChevronRight, 1));
            form_row("One day earlier or later", steps, cx).into_any_element()
        })
    }
}

/// What a repeat does, and for a task also what happens when somebody is late.
fn show(preview: &Preview, after_done: bool, late: Option<&'static str>, style: &Style) -> AnyElement {
    let c = &style.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .p(px(12.))
        .rounded(style.metrics.control_radius)
        .bg(c.selected)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_strong(style)
                .child(Icon::Repeat.size(px(14.)).text_color(c.accent_text))
                .child(preview.words.clone()),
        )
        .children((!after_done).then(|| div().pl(px(22.)).text_caption(style).child(preview.next_days(today()))))
        .children(late.map(|late| div().pl(px(22.)).text_caption(style).child(late)))
        .into_any_element()
}

fn today() -> Date {
    ZonedDateTime::now().date()
}

/// Lets something end, and says when.
fn end_rows(
    rows: FormGroup,
    ends: bool,
    end: &Entity<DatePickerState>,
    change: impl Fn(bool, &mut Window, &mut gpui_kit::App) + 'static,
    cx: &gpui_kit::App,
) -> FormGroup {
    let day = ends.then(|| DateField::new(end, "Ends on"));
    rows.child(switch("ends", "End date", ends, cx, change)).child(smooth("end-date").children(day))
}

impl Render for RepeatChoice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.end_moves) {
            let day = self.repeats.usual_end();
            self.end.update(cx, |end, cx| end.set_date(day, window, cx));
        }
        let choice = self.choice(cx);
        if self.is_slim {
            return div().w_full().child(choice);
        }
        let rows = FormGroup::new();
        if self.repeats.repeat().is_none() {
            return div().w_full().child(rows.child(choice.label("Repeat")));
        }
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.end_moves = true;
            this.change(|repeats| repeats.end(on.then(|| repeats.usual_end())), cx);
        });
        // The choice above it says already how it repeats.
        let next = self.repeats.preview().filter(|_| !self.repeats.is_after_done());
        let next = next.map(|preview| form_words(format!("Next: {}", preview.next_days(today())), cx));
        let late = self.repeats.late().map(|words| form_words(words, cx));
        let rows = rows
            .child(div().w_full().child(choice.label("Repeat")).children(next).children(late))
            .children(self.shifts(cx));
        let change = move |on, window: &mut Window, cx: &mut gpui_kit::App| change(&on, window, cx);
        div().w_full().child(end_rows(rows, self.repeats.ends().is_some(), &self.end, change, cx))
    }
}

/// Finds a day in the catalogue.
struct SpecialPicker {
    choice: WeakEntity<RepeatChoice>,
    search: Entity<InputState>,
    days: Loaded<Vec<SpecialDay>>,
}

impl SpecialPicker {
    fn new(choice: WeakEntity<RepeatChoice>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Easter, full moon, Diwali"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.days, async move { session.special_days().await });
        Self { choice, search, days: Loaded::Loading }
    }
}

impl Render for SpecialPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.search.read(cx).value().to_string();
        let picked = cx.listener(|this, day: &SpecialDay, window, cx| {
            let _ = this.choice.update(cx, |choice, cx| {
                let repeat = Repeat::Days { days: day.rule.clone(), until: None };
                cx.emit(RepeatEvent::Special(Box::new(day.clone())));
                choice.change(|repeats| repeats.choose(TaskRepeat { repeat, after_done: false }), cx);
            });
            close_dialog(window, cx);
        });
        let list = self.days.show(cx, |days| {
            special::list(days, &search, |_| false, move |day, window, cx| picked(day, window, cx), cx)
        });
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(FormGroup::new().child(Field::new(&self.search, "Search").icon(Icon::Search).bare()).child(list))
            .child(dialog_buttons(cancel, div(), None, cx))
    }
}
