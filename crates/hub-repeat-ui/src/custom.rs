//! The window for a repeat that is not among the usual ones. People put it together from fields or type it.

use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Role, SharedString, Toggled, WeakEntity, Window, div, px};
use hub_client::protocol::calendar::{ReadText, Repeat, TaskRepeat, When};
use hub_dates::{
    read::read_event,
    rule::{Fields, InMonth, Unit},
    weekday_name, without_end,
};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, Icon, Segmented, StyledText, close_dialog, date_state, dialog_buttons,
    dialog_content, high, region,
};
use jiff::civil::{Date, Weekday};

use crate::{Preview, RepeatChoice, end_fields, usual_end};

pub struct Custom {
    choice: WeakEntity<RepeatChoice>,
    when: When,
    is_task: bool,
    count: Entity<InputState>,
    fields: Fields,
    after_done: bool,
    /// What the fields cannot say. It counts until somebody changes one of them.
    typed: Option<Repeat>,
    text: Entity<InputState>,
    is_understood: bool,
    ends: Option<Date>,
    end: Entity<DatePickerState>,
}

impl Custom {
    pub fn new(
        choice: WeakEntity<RepeatChoice>,
        now: Option<(TaskRepeat, Option<Date>)>,
        when: When,
        is_task: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let day = when.start().date();
        let (now, ends) = now.unzip();
        let ends = ends.flatten();
        let read = now.as_ref().and_then(|now| Fields::read(&now.repeat, day));
        let typed = now.as_ref().filter(|_| read.is_none()).map(|now| now.repeat.clone());
        let fields = read.unwrap_or_else(|| Fields::starting(day));

        let every = if typed.is_some() { String::new() } else { fields.every.to_string() };
        let count = cx.new(|cx| InputState::new(window, cx).default_value(every));
        cx.subscribe(&count, |this, count, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let count = count.read(cx).value().trim().parse().ok();
                if let Some(every) = count.filter(|every| (1..=1000).contains(every)) {
                    this.fields.every = every;
                    this.typed = None;
                    cx.notify();
                }
            }
        })
        .detach();
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("every 3 weeks on Monday until June"));
        cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.read(window, cx),
            InputEvent::PressEnter { .. } => this.done(window, cx),
            _ => {}
        })
        .detach();
        let end = date_state(false, window, cx);
        end.update(cx, |end, cx| end.set_date(ends.unwrap_or_else(|| usual_end(day)), window, cx));
        cx.subscribe(&end, |this, end, _: &DatePickerEvent, cx| {
            if let Some(at) = end.read(cx).date_time().start().filter(|_| this.ends.is_some()) {
                this.ends = Some(at.date());
                cx.notify();
            }
        })
        .detach();
        Self {
            choice,
            when,
            is_task,
            count,
            fields,
            after_done: now.is_some_and(|now| now.after_done),
            typed,
            text,
            is_understood: false,
            ends,
            end,
        }
    }

    fn day(&self) -> Date {
        self.when.start().date()
    }

    /// The fields say how it repeats from now on.
    fn by_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typed = None;
        self.show_count(window, cx);
        cx.notify();
    }

    /// There is no number to show as long as the fields cannot say how it repeats.
    fn show_count(&self, window: &mut Window, cx: &mut Context<Self>) {
        let every = if self.typed.is_some() { String::new() } else { self.fields.every.to_string() };
        self.count.update(cx, |count, cx| count.set_value(every, window, cx));
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = ReadText {
            text: self.text.read(cx).value().to_string(),
            now: self.day().at(0, 0, 0, 0),
            time_zone: hub_client::time_zone(),
            clock_24: region().clock_24,
        };
        let repeat = read_event(&typed, &[]).ok().and_then(|draft| draft.repeat);
        self.is_understood = repeat.is_some();
        if let Some(repeat) = repeat {
            let (repeat, ends) = without_end(&repeat);
            self.ends = ends;
            if let Some(ends) = ends {
                self.end.update(cx, |end, cx| end.set_date(ends, window, cx));
            }
            match Fields::read(&repeat, self.day()) {
                Some(fields) => {
                    self.typed = None;
                    self.fields = fields;
                }
                None => {
                    self.after_done &= matches!(repeat, Repeat::Rule { .. });
                    self.typed = Some(repeat);
                }
            }
            self.show_count(window, cx);
        }
        cx.notify();
    }

    fn repeat(&self) -> TaskRepeat {
        let repeat = match &self.typed {
            Some(typed) => typed.clone(),
            None if self.after_done => self.fields.distance(),
            None => self.fields.repeat(self.day()),
        };
        TaskRepeat { repeat, after_done: self.after_done }
    }

    fn preview(&self) -> Option<Preview> {
        Preview::of(&self.repeat(), self.ends, &self.when)
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview().is_none() {
            return;
        }
        let (repeat, ends) = (self.repeat(), self.ends);
        let _ = self.choice.update(cx, |choice, cx| {
            (choice.repeat, choice.ends, choice.end_moves) = (Some(repeat), ends, true);
            choice.touched(cx);
        });
        close_dialog(window, cx);
    }

    fn how_often(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let units = Unit::ALL.map(|unit| unit.name(self.fields.every).into()).to_vec();
        let at = Unit::ALL.iter().position(|unit| self.typed.is_none() && *unit == self.fields.unit);
        let pick = cx.listener(|this, at: &usize, window, cx| {
            this.fields.unit = Unit::ALL[*at];
            this.by_fields(window, cx);
        });
        let line = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().w(px(72.)).flex_none().child(Field::new(&self.count, "Repeat every").bare().large()))
            .child(
                Choice::new("unit", units, at)
                    .in_form()
                    .placeholder("Custom")
                    .width(px(150.))
                    .on_pick(move |at, window, cx| pick(&at, window, cx)),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().text_label(&style).child("Repeat every"))
            .child(line)
            .into_any_element()
    }

    fn weekdays(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let first = region().first_weekday;
        let days = (0..7).map(|after| first.wrapping_add(after)).map(|day: Weekday| {
            let picked = self.fields.weekdays.contains(&day);
            let name = weekday_name(day);
            let toggle = cx.listener(move |this, _, window, cx| {
                match this.fields.weekdays.iter().position(|known| *known == day) {
                    // It has to be on some day.
                    Some(at) if this.fields.weekdays.len() > 1 => _ = this.fields.weekdays.remove(at),
                    Some(_) => {}
                    None => this.fields.weekdays.push(day),
                }
                this.by_fields(window, cx);
            });
            div()
                .id(SharedString::from(name))
                .role(Role::CheckBox)
                .aria_label(name)
                .aria_toggled(if picked { Toggled::True } else { Toggled::False })
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(high(32.))
                .rounded_full()
                .border_1()
                .border_color(if picked { c.accent } else { c.control_border })
                .when(picked, |this| this.bg(c.selected).text_color(c.accent_text))
                .hover(|this| this.bg(c.subtle_hover))
                .text_body(&style)
                .on_click(toggle)
                .child(&name[..3])
        });
        let days: Vec<_> = days.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().text_label(&style).child("On"))
            .child(div().flex().gap(px(6.)).children(days))
            .into_any_element()
    }

    fn in_month(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut choices = InMonth::choices(self.day());
        if !choices.contains(&self.fields.in_month) {
            choices.push(self.fields.in_month);
        }
        let at = choices.iter().position(|choice| *choice == self.fields.in_month);
        let names = choices.iter().map(|choice| choice.name(self.day()).into()).collect();
        let pick = cx.listener(move |this, at: &usize, window, cx| {
            this.fields.in_month = choices[*at];
            this.by_fields(window, cx);
        });
        Choice::new("in-month", names, at)
            .label("Day of the month")
            .on_pick(move |at, window, cx| pick(&at, window, cx))
            .into_any_element()
    }

    fn counted_from(&self, cx: &mut Context<Self>) -> AnyElement {
        let pick = cx.listener(|this, at: &usize, _, cx| {
            this.after_done = *at == 1;
            cx.notify();
        });
        let choice = Segmented::new(
            "from",
            &["Due date", "Completion date"],
            usize::from(self.after_done),
            move |at, window, cx| pick(&at, window, cx),
        )
        .notes(["Always due on the same days, such as every Friday", "Due again some time after someone completes it"]);
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().text_label(&cx.style()).child("Repeat from"))
            .child(div().flex().child(choice))
            .into_any_element()
    }
}

impl Render for Custom {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_by_fields = self.typed.is_none();
        let days = match self.fields.unit {
            _ if self.after_done || !is_by_fields => None,
            Unit::Week => Some(self.weekdays(cx)),
            Unit::Month => Some(self.in_month(cx)),
            Unit::Day | Unit::Year => None,
        };
        // Whatever comes with the moon does not come some time after anything.
        let can_count = self.is_task && !matches!(self.typed, Some(Repeat::Days { .. }));
        let counted_from = can_count.then(|| self.counted_from(cx));
        let change = cx.listener(|this, on: &bool, _, cx| {
            let day = this.end.read(cx).date_time().start().map(|at| at.date());
            this.ends = on.then(|| day.unwrap_or_else(|| usual_end(this.day())));
            cx.notify();
        });
        let is_empty = self.text.read(cx).value().trim().is_empty();
        let hint = match () {
            () if is_empty => Some("Examples: every other Friday, the last Sunday of every month, every full moon"),
            () if self.is_understood => None,
            () => Some("This isn't recognized as a repeat."),
        };
        let text = Field::new(&self.text, "Or type it").icon(Icon::Assistant);
        let preview = self.preview();
        let can_be = preview.is_some();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .py(px(4.))
            .child(self.how_often(cx))
            .children(days)
            .children(counted_from)
            .child(end_fields(self.ends.is_some(), &self.end, move |on, window, cx| change(&on, window, cx), cx))
            .child(match hint {
                Some(hint) => text.hint(hint),
                None => text,
            })
            .children(preview.map(|preview| preview.show(self.after_done, self.is_task, &style)));
        let done = cx.listener(|this, _, window, cx| this.done(window, cx));
        div().flex().flex_col().gap(px(14.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("done", "Done").primary().needs((!can_be).then_some("Select when it repeats")).on_click(done),
            Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}
