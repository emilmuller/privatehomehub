//! All there is to choose about how something repeats. People press the days, or write it. What is rare is further in.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Focusable, Role, SharedString, Stateful, Toggled, Window,
    div, px, size,
};
use hub_app::{Account, Loaded};
use hub_client::protocol::calendar::{Repeat, SpecialDay, TaskRepeat};
use hub_dates::{
    rule::{InMonth, LAST},
    weekday_name,
};
use hub_ui::{
    ActiveStyle, Button, DateField, Field, Icon, Kind, Reachable, Scrolls, Segmented, StyledText, high, region, smooth,
    wide,
};
use hub_views::calendar::repeats::{AFTER_DONE, Repeats, Way, days_of_month, is_workdays};
use jiff::civil::Weekday;

use crate::{RepeatChoice, RepeatEvent, special, today};

/// What is in the panel.
#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Days,
    /// The catalogue of days that move around.
    Special,
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const PLACES: [(i8, &str); 5] = [(1, "First"), (2, "Second"), (3, "Third"), (4, "Fourth"), (LAST, "Last")];

/// How wide it is, for the names of all kinds of repeats beside each other.
const WIDTH: f32 = 420.;
const GAP: f32 = 5.;

impl RepeatChoice {
    /// Beside the field in a form of one line.
    pub(crate) fn floating(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // It lies in the window, which can be a small one.
        let room = window.viewport_size() - size(px(56.), px(72.));
        let panel = self.panel(window, cx);
        div().id("repeat-panel").w(wide(WIDTH).min(room.width)).max_h(room.height).scrolls().child(panel)
    }

    pub(crate) fn panel(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.view {
            View::Days => self.days_view(cx),
            View::Special => self.special_view(cx),
        }
    }

    fn days_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let ways = self.repeats.ways();
        let at = self.repeats.way().and_then(|way| ways.iter().position(|known| *known == way));
        let go = cx.listener(|this, at: &usize, window, cx| {
            let way = this.repeats.ways()[*at];
            this.press(|repeats| repeats.go(way), window, cx);
        });
        let names: Vec<SharedString> = ways.iter().map(|way| way.name().into()).collect();
        let ways = Segmented::of("ways", names, at.unwrap_or(ways.len()), move |at, window, cx| go(&at, window, cx));
        let days = match self.repeats.way() {
            // The days of the week are what most people came for.
            None | Some(Way::Weekly) => Some(self.week(cx)),
            Some(Way::Monthly) => Some(self.month(cx)),
            Some(Way::Yearly) => Some(self.year(cx)),
            Some(Way::AfterDone) => Some(self.after_done(cx)),
            Some(Way::Daily) => None,
        };
        // Only what somebody typed can move the rest. Whoever presses one day after the other finds them where they were.
        let is_unknown = !self.is_understood && !self.text.read(cx).value().trim().is_empty();
        let hint =
            is_unknown.then(|| div().pt(px(8.)).text_caption(&style).child("This isn't recognized as a repeat."));
        div()
            .flex()
            .flex_col()
            .gap(px(11.))
            .child(
                div()
                    .child(Field::new(&self.text, "Repeat in words").bare().icon(Icon::Repeat))
                    .child(smooth("repeat-hint").children(hint)),
            )
            // As wide as its words.
            .child(div().flex().child(ways))
            .children(days)
            .children(self.stepper(cx))
            .children(self.end(cx))
            .child(self.outcome(cx))
            .into_any_element()
    }

    /// One of many small things to press. Several can be lit.
    fn chip(
        &self,
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        text: impl Into<SharedString>,
        is_picked: bool,
        change: impl Fn(&mut Repeats) -> bool + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let press = cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.press(|repeats| change(repeats), window, cx);
        });
        Self::pill(id, name, text, is_picked, cx).on_click(press).reachable(cx)
    }

    fn pill(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        text: impl Into<SharedString>,
        is_picked: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id(id)
            .role(Role::CheckBox)
            .aria_label(name)
            .aria_toggled(if is_picked { Toggled::True } else { Toggled::False })
            .flex()
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .items_center()
            .justify_center()
            .h(high(28.))
            .rounded_full()
            .text_body(&style)
            .map(|this| match is_picked {
                true => this.bg(c.accent_ground).text_color(c.on_accent).hover(|this| this.bg(c.accent_hover)),
                false => this.bg(c.control).hover(|this| this.bg(c.control_hover)),
            })
            .child(text.into())
    }

    /// The seven days in the order of the region, beside each other.
    fn weekdays(
        &self,
        id: &'static str,
        is_picked: impl Fn(Weekday) -> bool,
        change: fn(&mut Repeats, Weekday) -> bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let first = region().first_weekday;
        let days = (0..7).map(|after| first.wrapping_add(after)).map(|day: Weekday| {
            let name = weekday_name(day);
            let id = (id, day.to_monday_zero_offset() as usize);
            self.chip(id, name, &name[..3], is_picked(day), move |repeats| change(repeats, day), cx)
        });
        let days: Vec<_> = days.collect();
        line().children(days)
    }

    fn week(&self, cx: &mut Context<Self>) -> AnyElement {
        let picked = match self.repeats.fields() {
            Some(fields) if self.repeats.way() == Some(Way::Weekly) => fields.weekdays.clone(),
            _ => vec![],
        };
        let is_workweek = is_workdays(&picked);
        let days = self.weekdays("on", |day| picked.contains(&day), Repeats::toggle_weekday, cx);
        let workdays =
            self.chip("workdays", "Monday to Friday", "Monday to Friday", is_workweek, Repeats::toggle_workdays, cx);
        // A day that moves around has no weekday, so it stands beside them.
        let special =
            Self::pill("special", "Holiday or moon phase", "Holiday or moon phase", self.repeats.is_special(), cx)
                .on_click(cx.listener(|this, _, window, cx| this.look_for_special(window, cx)))
                .reachable(cx);
        lines().child(days).child(line().child(workdays).child(special.flex_grow(1.3))).into_any_element()
    }

    fn month(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(fields) = self.repeats.fields() else { return div().into_any_element() };
        let is_nth = matches!(fields.in_month, InMonth::Nth(..));
        let count = cx.listener(|this, at: &usize, window, cx| {
            this.press(|repeats| repeats.count_by_place(*at == 1), window, cx);
        });
        let kind = Segmented::new("in-month", &["Day of the month", "Day of the week"], usize::from(is_nth), {
            move |at, window, cx| count(&at, window, cx)
        });
        let days = match &fields.in_month {
            InMonth::Days(picked) => {
                let mut rows = vec![];
                let mut row = line();
                for (at, day) in days_of_month().enumerate() {
                    let (name, text) = match day {
                        LAST => ("Last day of the month".into(), "Last day".into()),
                        day => (SharedString::from(format!("Day {day}")), SharedString::from(day.to_string())),
                    };
                    let chip = self.chip(
                        ("day", at),
                        name,
                        text,
                        picked.contains(&day),
                        move |repeats| repeats.toggle_day(day),
                        cx,
                    );
                    // It takes the places of the four days that are left in the last row.
                    row = row.child(if day == LAST { chip.flex_grow(4.) } else { chip });
                    if at % 7 == 6 || day == LAST {
                        rows.push(std::mem::replace(&mut row, line()));
                    }
                }
                lines().children(rows)
            }
            InMonth::Nth(picked, weekday) => {
                let places = PLACES.map(|(nth, name)| {
                    self.chip(name, name, name, picked.contains(&nth), move |repeats| repeats.toggle_nth(nth), cx)
                });
                let weekday = *weekday;
                lines().child(line().children(places)).child(self.weekdays(
                    "nth",
                    |day| day == weekday,
                    Repeats::set_nth_weekday,
                    cx,
                ))
            }
        };
        lines().gap(px(10.)).child(div().flex().child(kind)).child(days).into_any_element()
    }

    fn year(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(fields) = self.repeats.fields() else { return div().into_any_element() };
        let months: Vec<_> = MONTHS
            .iter()
            .zip(1_i8..)
            .map(|(name, month)| {
                let is_picked = fields.months.contains(&month);
                self.chip(*name, *name, *name, is_picked, move |repeats| repeats.toggle_month(month), cx)
            })
            .collect();
        let mut months = months.into_iter();
        let rows = [line().children(months.by_ref().take(6)), line().children(months)];
        lines().gap(px(12.)).child(lines().children(rows)).child(self.month(cx)).into_any_element()
    }

    fn after_done(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.repeats.fields().map(|fields| (fields.every, fields.unit));
        let all = AFTER_DONE.map(|(every, unit)| {
            let name = SharedString::from(format!("{every} {}", unit.name(every)));
            let is_picked = now == Some((every, unit));
            self.chip(name.clone(), name.clone(), name, is_picked, move |repeats| repeats.after(every, unit), cx)
        });
        let mut all = all.into_iter();
        let rows = [line().children(all.by_ref().take(3)), line().children(all)];
        lines().children(rows).into_any_element()
    }

    /// How many weeks or so are between them.
    fn stepper(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let step = |id, icon, name: &'static str, by: i32, change: fn(&mut Repeats, i32) -> bool| {
            Button::icon_only(id, icon, name)
                .kind(Kind::Standard)
                .small()
                .on_click(cx.listener(move |this, _, window, cx| this.press(|repeats| change(repeats, by), window, cx)))
        };
        let (words, less, more) = if let Some(shifted) = self.repeats.shifted() {
            let words = match shifted {
                0 => "On the day itself".into(),
                -1 => "One day earlier".into(),
                1 => "One day later".into(),
                days => format!("{} days {}", days.abs(), if days < 0 { "earlier" } else { "later" }),
            };
            let less = step("earlier", Icon::Named("minus"), "One day earlier", -1, Repeats::shift);
            (words, less, step("later", Icon::Add, "One day later", 1, Repeats::shift))
        } else {
            let fields = self.repeats.fields().filter(|_| self.repeats.way().is_some())?;
            let (every, unit) = (fields.every, fields.unit);
            let words = match (self.repeats.is_after_done(), every) {
                (true, _) => format!("{every} {} after completion", unit.name(every)),
                (false, 1) => format!("Every {}", unit.name(1)),
                (false, _) => format!("Every {every} {}", unit.name(every)),
            };
            let less = step("less", Icon::Named("minus"), "Less time between", -1, Repeats::step).disabled(every == 1);
            (words, less, step("more", Icon::Add, "More time between", 1, Repeats::step))
        };
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_body(&style)
            .child(div().flex_1().min_w_0().child(words))
            .child(less)
            .child(more);
        Some(row.into_any_element())
    }

    fn look_for_special(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = View::Special;
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        window.focus(&self.search.focus_handle(cx), cx);
        if !matches!(self.special, Loaded::Ready(_)) {
            let session = Account::session(cx);
            Loaded::fetch(cx, |this: &mut Self| &mut this.special, async move { session.special_days().await });
        }
        cx.notify();
    }

    fn end(&self, cx: &App) -> Option<AnyElement> {
        self.repeats.repeat()?;
        let style = cx.style();
        let day = DateField::new(&self.end, "").optional("Never");
        let row = div().flex().items_center().gap(px(8.)).text_body(&style);
        Some(row.child(div().flex_1().child("End date")).child(div().w(wide(170.)).child(day)).into_any_element())
    }

    /// What it does then, and the way out.
    fn outcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let words = self.repeats.preview().map(|preview| {
            let caption = |words: String| div().pl(px(22.)).text_caption(&style).child(words);
            let next = (!self.repeats.is_after_done()).then(|| format!("Next: {}", preview.next_days(today())));
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_strong(&style)
                        .child(Icon::Repeat.size(px(14.)).flex_none().text_color(c.accent_text))
                        .child(div().min_w_0().child(preview.words.clone())),
                )
                .children(next.map(caption))
                .children(self.moved().map(caption))
                .children(self.repeats.late().map(|late| caption(late.into())))
        });
        let never = self.repeats.repeat().map(|_| {
            Button::new("never", "Don't repeat").kind(Kind::Subtle).on_click(cx.listener(|this, _, window, cx| {
                this.press(|repeats| repeats.set(None), window, cx);
            }))
        });
        let done = Button::new("done", "Done").primary().on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let buttons = div().flex().items_center().children(never).child(div().flex_1()).child(done);
        div().flex().flex_col().gap(px(12.)).children(words).child(buttons).into_any_element()
    }

    fn special_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search.read(cx).value().to_string();
        let picked = cx.listener(|this, day: &SpecialDay, window, cx| {
            let repeat = Repeat::Days { days: day.rule.clone(), until: None };
            cx.emit(RepeatEvent::Special(Box::new(day.clone())));
            this.press(|repeats| repeats.choose(TaskRepeat { repeat, after_done: false }), window, cx);
            this.back(window, cx);
        });
        let now = self.repeats.repeat().map(|known| known.repeat.clone());
        let is_picked = move |day: &SpecialDay| matches!(&now, Some(Repeat::Days { days, .. }) if *days == day.rule);
        let list = self.special.show(cx, |days| {
            special::list(days, &search, is_picked, move |day, window, cx| picked(day, window, cx), cx)
        });
        let back = Button::back("back").on_click(cx.listener(|this, _, window, cx| this.back(window, cx)));
        let search = Field::new(&self.search, "Search").icon(Icon::Search).bare();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().items_center().gap(px(8.)).child(back).child(div().flex_1().child(search)))
            .child(list)
            .into_any_element()
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = View::Days;
        window.focus(&self.text.focus_handle(cx), cx);
        cx.notify();
    }
}

fn line() -> Div {
    div().flex().gap(px(GAP))
}

fn lines() -> Div {
    div().flex().flex_col().gap(px(GAP))
}
