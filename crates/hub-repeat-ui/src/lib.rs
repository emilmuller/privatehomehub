//! Choosing how something repeats, the same way for an event and for a task.
//!
//! - [`RepeatChoice`] is the field: the usual repeats of its day, and what the chosen one does.
//! - `custom` is the window for all others, and `rule` what stands in it.
//! - [`special`] lists the feasts, moon phases and other days that move around.

mod custom;
pub mod special;

use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Focusable, SharedString, WeakEntity, Window, div, px};
use hub_app::{Account, Loaded};
use hub_client::protocol::calendar::{Repeat, Shift, SpecialDay, TaskRepeat, When};
use hub_dates::{common_repeats, describe_task, end_on, move_rule, rule, tidy_rule, without_end};
use hub_ui::{
    Asked, Button, Choice, DateField, Field, FormGroup, Icon, Kind, Picked, Style, StyledText, close_dialog,
    date_state, dialog_buttons, form_row, form_words, open_dialog, smooth, switch,
};
use jiff::{ToSpan, ZonedDateTime, civil::Date};

/// What has changed, for the form it is part of.
pub enum RepeatEvent {
    Changed,
    /// It cannot begin on a day that it does not happen on, so it begins here.
    StartsOn(Date),
    /// Somebody chose this day from the catalogue.
    Special(Box<SpecialDay>),
}

/// How something repeats, or that it does not.
pub struct RepeatChoice {
    /// When it is the first time.
    when: When,
    /// Without its last day, which is in `ends`.
    repeat: Option<TaskRepeat>,
    ends: Option<Date>,
    end: Entity<DatePickerState>,
    /// Where the field for the last day has to go at the next chance, because only its own window can do that.
    end_moves: bool,
    /// What it was when somebody opened it, and on which day. The hub moves it along with an event that is moved.
    kept: Option<(TaskRepeat, Date)>,
    is_task: bool,
    is_slim: bool,
    preview: Option<Preview>,
}

/// What a repeat does.
#[derive(Clone, PartialEq)]
struct Preview {
    first: When,
    /// Such as `Every full moon`.
    words: SharedString,
    /// The first few times.
    days: Vec<Date>,
}

impl EventEmitter<RepeatEvent> for RepeatChoice {}

/// So many times are shown in advance.
const AHEAD: usize = 4;

/// How often tasks are due again after they were done, as rules.
const AFTER_DONE: [&str; 5] =
    ["FREQ=WEEKLY", "FREQ=WEEKLY;INTERVAL=2", "FREQ=MONTHLY", "FREQ=MONTHLY;INTERVAL=3", "FREQ=YEARLY"];

impl RepeatChoice {
    /// For an event.
    pub fn new(repeat: Option<Repeat>, when: When, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let repeat = repeat.map(|repeat| TaskRepeat { repeat, after_done: false });
        Self::make(repeat, when, false, window, cx)
    }

    /// For a task, which can also be due again some time after it was done.
    pub fn for_task(repeat: Option<TaskRepeat>, due: Date, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::make(repeat, When::Days { first: due, last: due }, true, window, cx)
    }

    fn make(
        repeat: Option<TaskRepeat>,
        when: When,
        is_task: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let day = when.start().date();
        let end = date_state(false, window, cx);
        cx.subscribe(&end, |this, end, _: &DatePickerEvent, cx| {
            let day = end.read(cx).date_time().start().map(|at| at.date());
            if this.ends.is_some() && day.is_some() && day != this.ends {
                this.ends = day;
                this.touched(cx);
            }
        })
        .detach();
        let kept = repeat.clone().map(|repeat| (repeat, day));
        let mut this = Self {
            when,
            repeat: None,
            ends: None,
            end,
            end_moves: false,
            kept,
            is_task,
            is_slim: false,
            preview: None,
        };
        this.take(repeat);
        this.preview = this.look_ahead();
        this
    }

    /// Just the list to choose from, for a form in one line. What it does is for the form to show, see
    /// [`in_a_line`](Self::in_a_line).
    pub fn slim(mut self) -> Self {
        self.is_slim = true;
        self
    }

    /// The first day.
    pub fn starts(&self) -> Date {
        self.when.start().date()
    }

    pub fn value(&self) -> Option<TaskRepeat> {
        if let Some((kept, day)) = &self.kept
            && (!self.is_task || *day == self.starts())
        {
            return Some(kept.clone());
        }
        let TaskRepeat { repeat, after_done } = self.repeat.clone()?;
        let repeat = self.ends.map_or_else(|| repeat.clone(), |last| end_on(&self.when, &repeat, last));
        Some(TaskRepeat { repeat, after_done })
    }

    /// Sets it from outside, such as from a sentence.
    pub fn set(&mut self, repeat: Option<TaskRepeat>, cx: &mut Context<Self>) {
        self.take(repeat);
        self.touched(cx);
    }

    /// It begins at another time now, and the repeat goes along: every Tuesday becomes every Wednesday.
    pub fn follow(&mut self, when: When, cx: &mut Context<Self>) {
        if self.when == when {
            return;
        }
        let (from, to) = (self.starts(), when.start().date());
        self.when = when;
        if let Some(known) = &mut self.repeat
            // Several days a week are those days, whichever is the first. An event that was there is moved by the hub.
            && (rule::weekdays(&known.repeat) < 2 || self.kept.is_some() && !self.is_task)
        {
            known.repeat = move_rule(&known.repeat, from, to);
        }
        self.look(cx);
    }

    fn take(&mut self, repeat: Option<TaskRepeat>) {
        (self.repeat, self.ends) = match repeat {
            None => (None, None),
            Some(TaskRepeat { repeat, after_done }) => {
                let (repeat, ends) = without_end(&repeat);
                (Some(TaskRepeat { repeat, after_done }), ends)
            }
        };
        self.end_moves = true;
    }

    fn touched(&mut self, cx: &mut Context<Self>) {
        self.kept = None;
        self.look(cx);
        cx.emit(RepeatEvent::Changed);
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        self.preview = self.look_ahead();
        if let Some(first) = self.preview.as_ref().map(|preview| preview.first.clone())
            && first != self.when
        {
            self.when = first;
            cx.emit(RepeatEvent::StartsOn(self.starts()));
        }
        cx.notify();
    }

    fn look_ahead(&self) -> Option<Preview> {
        Preview::of(self.repeat.as_ref()?, self.ends, &self.when)
    }

    /// What it does, in one line under a form.
    pub fn in_a_line(&self, style: &Style) -> Option<AnyElement> {
        let preview = self.preview.as_ref()?;
        let after_done = self.repeat.as_ref().is_some_and(|repeat| repeat.after_done);
        let days = (!after_done).then(|| format!("   ·   Next: {}", preview.next_days()));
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
        let (choice, when, is_task) = (cx.entity().downgrade(), self.when.clone(), self.is_task);
        let now = self.repeat.clone().map(|repeat| (repeat, self.ends));
        let make = move |window: &mut Window, cx: &mut gpui_kit::App| {
            cx.new(|cx| custom::Custom::new(choice, now, when, is_task, window, cx))
        };
        open_dialog("Custom repeat", px(480.), make, window, cx);
    }

    /// The day before or after a special day, or further from it.
    fn shift(&mut self, by: i32, cx: &mut Context<Self>) {
        if let Some(TaskRepeat { repeat: Repeat::Days { days, .. }, .. }) = &mut self.repeat {
            let shift = match days.shifts.last() {
                Some(Shift::Days { days: shift }) => {
                    let shift = *shift;
                    days.shifts.pop();
                    shift
                }
                _ => 0,
            };
            let shift = (shift + by).clamp(-180, 180);
            if shift != 0 {
                days.shifts.push(Shift::Days { days: shift });
            }
        }
        self.touched(cx);
    }

    fn choice(&self, cx: &mut Context<Self>) -> Choice {
        let common = common_repeats(self.starts()).into_iter().map(|(name, rule)| (name, rule, false));
        let after = AFTER_DONE.into_iter().filter(|_| self.is_task).map(|rule| {
            let repeat = TaskRepeat { repeat: Repeat::Rule { rule: rule.into() }, after_done: true };
            (describe_task(&repeat, self.starts()), rule.to_owned(), true)
        });
        let known: Vec<(String, String, bool)> = common.chain(after).collect();
        let mut options: Vec<Picked> = vec!["Does not repeat".into()];
        for (at, (name, _, after_done)) in known.iter().enumerate() {
            let option = Picked::from(name.clone());
            let is_first = at == 0 || known[at - 1].2 != *after_done;
            options.push(match (self.is_task && is_first, after_done) {
                (true, false) => option.heading("On a schedule").divided(),
                (true, true) => option.heading("After completion").divided(),
                _ => option,
            });
        }
        let more = options.len();
        options.push(Picked::from("Repeat on a holiday or moon phase").divided());
        options.push("Custom".into());
        let selected = match &self.repeat {
            // In one line the field itself has to say what it is for.
            None => (!self.is_slim).then_some(0),
            Some(repeat) => {
                let is_same = |(_, rule, after_done): &(String, String, bool)| {
                    self.ends.is_none()
                        && *after_done == repeat.after_done
                        && matches!(&repeat.repeat, Repeat::Rule { rule: chosen } if rule::is_same(chosen, rule))
                };
                known.iter().position(is_same).map(|at| at + 1).or_else(|| {
                    let words = self.preview.as_ref().map_or("Custom".into(), |preview| preview.words.clone());
                    options.push(Picked::from(words).divided());
                    Some(options.len() - 1)
                })
            }
        };
        let pick = cx.listener(move |this, index: &usize, window, cx| match *index {
            0 => {
                this.take(None);
                this.touched(cx);
            }
            index if index < more => {
                let (_, rule, after_done) = known[index - 1].clone();
                this.repeat = Some(TaskRepeat { repeat: Repeat::Rule { rule }, after_done });
                this.touched(cx);
            }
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
        let is_special = matches!(&self.repeat, Some(TaskRepeat { repeat: Repeat::Days { .. }, .. }));
        let step = |id, name: &'static str, icon, by: i32| {
            Button::icon_only(id, icon, name)
                .kind(Kind::Standard)
                .on_click(cx.listener(move |this, _, _, cx| this.shift(by, cx)))
        };
        is_special.then(|| {
            let steps = div()
                .flex()
                .gap(px(8.))
                .child(step("earlier", "One day earlier", Icon::ChevronLeft, -1))
                .child(step("later", "One day later", Icon::ChevronRight, 1));
            form_row("One day earlier or later", steps, cx).into_any_element()
        })
    }
}

impl Preview {
    fn of(repeat: &TaskRepeat, ends: Option<Date>, when: &When) -> Option<Self> {
        let zone = hub_dates::time_zone(&hub_client::time_zone()).ok()?;
        let start = when.start().date();
        let whole = ends.map_or_else(|| repeat.repeat.clone(), |last| end_on(when, &repeat.repeat, last));
        if repeat.after_done {
            let whole = TaskRepeat { repeat: whole, after_done: true };
            return Some(Self { first: when.clone(), words: describe_task(&whole, start).into(), days: vec![] });
        }
        let (first, whole) = tidy_rule(when, &whole, &zone).ok()?;
        let next = hub_dates::next(&first, &whole, AHEAD, &zone).ok()?;
        Some(Self {
            words: hub_dates::describe(&first, &whole).into(),
            days: next.into_iter().map(|happening| happening.when.start().date()).collect(),
            first,
        })
    }

    /// Such as `Fri 25 Dec   ·   Fri 1 Jan 2027`.
    fn next_days(&self) -> String {
        let mut words: Vec<String> = Vec::new();
        let mut year = ZonedDateTime::now().year();
        for day in &self.days {
            let with_year = year != day.year();
            words.push(day.strftime(if with_year { "%a %-d %b %Y" } else { "%a %-d %b" }).to_string());
            year = day.year();
        }
        words.join("   ·   ")
    }

    /// What it does, and for a task also what happens when somebody is late.
    fn show(&self, after_done: bool, is_task: bool, style: &Style) -> AnyElement {
        let c = &style.colors;
        let late = late(after_done, is_task);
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
                    .child(self.words.clone()),
            )
            .children((!after_done).then(|| div().pl(px(22.)).text_caption(style).child(self.next_days())))
            .children(late.map(|late| div().pl(px(22.)).text_caption(style).child(late)))
            .into_any_element()
    }
}

/// What happens when somebody is late.
fn late(after_done: bool, is_task: bool) -> Option<&'static str> {
    match (is_task, after_done) {
        (false, _) => None,
        (true, false) => Some("If a task is missed, the next date replaces it."),
        (true, true) => Some("The next due date is set when the task is completed. Until then, it stays overdue."),
    }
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

/// The last day that something gets if nobody has said which.
fn usual_end(start: Date) -> Date {
    start.saturating_add(3.months())
}

impl Render for RepeatChoice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.end_moves) {
            let day = self.ends.unwrap_or_else(|| usual_end(self.starts()));
            self.end.update(cx, |end, cx| end.set_date(day, window, cx));
        }
        let choice = self.choice(cx);
        if self.is_slim {
            return div().w_full().child(choice);
        }
        let rows = FormGroup::new();
        let Some(repeat) = &self.repeat else { return div().w_full().child(rows.child(choice.label("Repeat"))) };
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.ends = on.then(|| usual_end(this.starts()));
            this.end_moves = true;
            this.touched(cx);
        });
        // The choice above it says already how it repeats.
        let next = self.preview.as_ref().filter(|_| !repeat.after_done).map(|preview| preview.next_days());
        let next = next.map(|days| form_words(format!("Next: {days}"), cx));
        let late = late(repeat.after_done, self.is_task).map(|words| form_words(words, cx));
        let rows = rows
            .child(div().w_full().child(choice.label("Repeat")).children(next).children(late))
            .children(self.shifts(cx));
        let change = move |on, window: &mut Window, cx: &mut gpui_kit::App| change(&on, window, cx);
        div().w_full().child(end_rows(rows, self.ends.is_some(), &self.end, change, cx))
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
                choice.repeat = Some(TaskRepeat { repeat, after_done: false });
                cx.emit(RepeatEvent::Special(Box::new(day.clone())));
                choice.touched(cx);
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
