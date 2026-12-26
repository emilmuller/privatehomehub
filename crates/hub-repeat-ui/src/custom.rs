//! The window for a repeat that is not among the usual ones. People put it together from fields or type it.

use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Role, SharedString, Toggled, WeakEntity, Window, div, px};
use hub_dates::{
    rule::{Fields, Unit},
    weekday_name,
};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, FormGroup, Icon, Labeled, Segmented, StyledText, close_dialog, date_state,
    dialog_buttons, dialog_content, high, region,
};
use hub_views::calendar::repeats::Custom;
use jiff::civil::Weekday;

use crate::{RepeatChoice, end_rows, show};

pub struct CustomRepeat {
    choice: WeakEntity<RepeatChoice>,
    custom: Custom,
    count: Entity<InputState>,
    text: Entity<InputState>,
    is_understood: bool,
    end: Entity<DatePickerState>,
}

impl CustomRepeat {
    pub fn new(choice: WeakEntity<RepeatChoice>, custom: Custom, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let count = cx.new(|cx| InputState::new(window, cx).default_value(count_of(&custom)));
        cx.subscribe(&count, |this, count, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let count = count.read(cx).value().trim().parse().ok();
                if let Some(every) = count.filter(|every| (1..=1000).contains(every)) {
                    this.custom.by_fields(|fields| fields.every = every);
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
        end.update(cx, |end, cx| end.set_date(custom.usual_end(), window, cx));
        cx.subscribe(&end, |this, end, _: &DatePickerEvent, cx| {
            if let Some(at) = end.read(cx).date_time().start().filter(|_| this.custom.ends.is_some()) {
                this.custom.ends = Some(at.date());
                cx.notify();
            }
        })
        .detach();
        Self { choice, custom, count, text, is_understood: false, end }
    }

    /// The fields say how it repeats from now on.
    fn by_fields(&mut self, change: impl FnOnce(&mut Fields), window: &mut Window, cx: &mut Context<Self>) {
        self.custom.by_fields(change);
        self.show_count(window, cx);
        cx.notify();
    }

    fn show_count(&self, window: &mut Window, cx: &mut Context<Self>) {
        let every = count_of(&self.custom);
        self.count.update(cx, |count, cx| count.set_value(every, window, cx));
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().to_string();
        self.is_understood = self.custom.read(text, hub_client::time_zone(), region().clock_24);
        if self.is_understood {
            if let Some(ends) = self.custom.ends {
                self.end.update(cx, |end, cx| end.set_date(ends, window, cx));
            }
            self.show_count(window, cx);
        }
        cx.notify();
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.custom.preview().is_none() {
            return;
        }
        let _ = self.choice.update(cx, |choice, cx| {
            choice.end_moves = true;
            choice.change(|repeats| repeats.set_custom(&self.custom), cx);
        });
        close_dialog(window, cx);
    }

    fn how_often(&self, cx: &mut Context<Self>) -> AnyElement {
        let fields = self.custom.fields();
        let units = Unit::ALL.map(|unit| unit.name(fields.map_or(1, |fields| fields.every)).into()).to_vec();
        let at = Unit::ALL.iter().position(|unit| fields.is_some_and(|fields| *unit == fields.unit));
        let pick = cx.listener(|this, at: &usize, window, cx| {
            this.by_fields(|fields| fields.unit = Unit::ALL[*at], window, cx);
        });
        let unit = Choice::new("unit", units, at).placeholder("Custom");
        let unit = div().min_w_0().mr(px(-2.)).child(unit.on_pick(move |at, window, cx| pick(&at, window, cx)));
        div()
            .w_full()
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(Field::new(&self.count, "Repeat every")))
            .child(unit.pr(px(14.)))
            .into_any_element()
    }

    fn weekdays(&self, fields: &Fields, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let first = region().first_weekday;
        let days = (0..7).map(|after| first.wrapping_add(after)).map(|day: Weekday| {
            let picked = fields.weekdays.contains(&day);
            let name = weekday_name(day);
            let toggle = cx.listener(move |this, _, window, cx| {
                this.custom.toggle(day);
                this.show_count(window, cx);
                cx.notify();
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
                .map(|this| match picked {
                    true => this.bg(c.accent_ground).text_color(c.on_accent).hover(|this| this.bg(c.accent_hover)),
                    false => this.bg(c.control).hover(|this| this.bg(c.control_hover)),
                })
                .text_body(&style)
                .on_click(toggle)
                .child(&name[..3])
        });
        let days: Vec<_> = days.collect();
        Labeled::new("On", div().flex().gap(px(6.)).children(days)).wide().into_any_element()
    }

    fn in_month(&self, fields: &Fields, cx: &mut Context<Self>) -> AnyElement {
        let choices = self.custom.days_of_month();
        let at = choices.iter().position(|choice| *choice == fields.in_month);
        let names = choices.iter().map(|choice| choice.name(self.custom.day()).into()).collect();
        let pick = cx.listener(move |this, at: &usize, window, cx| {
            this.by_fields(|fields| fields.in_month = choices[*at], window, cx);
        });
        Choice::new("in-month", names, at)
            .label("Day of the month")
            .on_pick(move |at, window, cx| pick(&at, window, cx))
            .into_any_element()
    }

    fn counted_from(&self, cx: &mut Context<Self>) -> AnyElement {
        let pick = cx.listener(|this, at: &usize, _, cx| {
            this.custom.after_done = *at == 1;
            cx.notify();
        });
        let choice = Segmented::new(
            "from",
            &["Due date", "Completion date"],
            usize::from(self.custom.after_done),
            move |at, window, cx| pick(&at, window, cx),
        )
        .notes(["Always due on the same days, such as every Friday", "Due again some time after someone completes it"]);
        Labeled::new("Repeat from", choice).into_any_element()
    }
}

/// There is no number to show as long as the fields cannot say how it repeats.
fn count_of(custom: &Custom) -> String {
    custom.fields().map(|fields| fields.every.to_string()).unwrap_or_default()
}

impl Render for CustomRepeat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let days = match self.custom.fields().filter(|_| !self.custom.after_done) {
            Some(fields) if fields.unit == Unit::Week => Some(self.weekdays(fields, cx)),
            Some(fields) if fields.unit == Unit::Month => Some(self.in_month(fields, cx)),
            _ => None,
        };
        let counted_from = self.custom.can_count_from_done().then(|| self.counted_from(cx));
        let change = cx.listener(|this, on: &bool, _, cx| {
            let day = this.end.read(cx).date_time().start().map(|at| at.date());
            this.custom.ends = on.then(|| day.unwrap_or_else(|| this.custom.usual_end()));
            cx.notify();
        });
        let is_empty = self.text.read(cx).value().trim().is_empty();
        let hint = match () {
            () if is_empty => Some("Examples: every other Friday, the last Sunday of every month, every full moon"),
            () if self.is_understood => None,
            () => Some("This isn't recognized as a repeat."),
        };
        let rows = FormGroup::new().child(self.how_often(cx)).children(days).children(counted_from);
        let text = Field::new(&self.text, "Or type it").bare().icon(Icon::Assistant);
        let typed = FormGroup::new().title("Or type it").child(text);
        let preview = self.custom.preview();
        let can_be = preview.is_some();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .py(px(4.))
            .child(end_rows(
                rows,
                self.custom.ends.is_some(),
                &self.end,
                move |on, window, cx| change(&on, window, cx),
                cx,
            ))
            .child(match hint {
                Some(hint) => typed.note(hint),
                None => typed,
            })
            .children(preview.map(|preview| show(&preview, self.custom.after_done, self.custom.late(), &style)));
        let done = cx.listener(|this, _, window, cx| this.done(window, cx));
        div().flex().flex_col().gap(px(14.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("done", "Done").primary().needs((!can_be).then_some("Select when it repeats")).on_click(done),
            Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}
