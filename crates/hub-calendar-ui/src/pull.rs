//! Pulling over the hours: from an empty place it draws a new event, and from the end of an event it makes that longer
//! or shorter.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, MouseButton, MouseMoveEvent, Pixels, Stateful, Window, div, px, relative};
use hub_ui::{ActiveStyle, StyledText, region};
use hub_views::calendar::moving::{Pull, minute};
use jiff::{
    SpanRelativeTo, Unit,
    civil::{Date, DateTime},
};

use crate::{drag::Landing, page::CalendarPage, week::hour_high};

/// The new event in the column of its day.
pub fn draw(pull: &Pull, day: Date, cx: &Context<CalendarPage>) -> Option<AnyElement> {
    let (from, to) = pull.drawn()?;
    Landing { from, to, lasts_days: false, title: None }.draw(day, cx)
}

impl Landing {
    /// The part of it in the column of a day.
    pub fn draw(&self, day: Date, cx: &Context<CalendarPage>) -> Option<AnyElement> {
        let since_midnight =
            |at: DateTime| (at - minute(day, 0)).total((Unit::Minute, SpanRelativeTo::days_are_24_hours()));
        let from = since_midnight(self.from).ok()?.max(0.);
        let to = since_midnight(self.to).ok()?.min(24. * 60.);
        if from >= to {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let time = |at: DateTime| region().time(at.time());
        let of_a_day = |minutes: f64| relative(minutes as f32 / (24. * 60.));
        Some(
            div()
                .absolute()
                .top(of_a_day(from))
                .h(of_a_day(to - from))
                .left(px(2.))
                .right(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(c.selected_border)
                .bg(if self.title.is_some() { c.flyout.blend(c.accent.opacity(0.3)) } else { c.selected })
                .px(px(9.))
                .pt(px(5.))
                .overflow_hidden()
                .text_caption(&style)
                .text_color(c.accent_text)
                .children(
                    self.title
                        .clone()
                        .map(|title| div().truncate().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title)),
                )
                .when(!self.lasts_days, |this| this.child(format!("{} to {}", time(self.from), time(self.to))))
                .into_any_element(),
        )
    }
}

impl CalendarPage {
    fn pull_to(&mut self, pointer: Pixels, cx: &mut Context<Self>) {
        let top = self.hours.bounds().top() + self.hours.offset().y;
        let minutes = f32::from(pointer - top) / hour_high() * 60.;
        if self.pull.as_mut().is_some_and(|pull| pull.go_to(minutes)) {
            cx.notify();
        }
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.take() else { return };
        cx.notify();
        if let Some((from, to)) = pull.drawn() {
            self.new_event_until(from, to, window, cx);
        } else if let Some((before, after)) = pull.stretched(&self.zone) {
            self.change_when(before, after.when, window, cx);
        }
    }
}

/// Lets people pull over everything that is in here.
pub fn follow(hours: Stateful<gpui_kit::Div>, cx: &mut Context<CalendarPage>) -> Stateful<gpui_kit::Div> {
    let done = |this: &mut CalendarPage, _: &gpui_kit::MouseUpEvent, window: &mut Window, cx: &mut Context<_>| {
        this.let_go(window, cx);
    };
    hours
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| match event.pressed_button {
            Some(MouseButton::Left) => this.pull_to(event.position.y, cx),
            // The button went up where nobody saw it.
            _ => this.let_go(window, cx),
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(done))
        .on_mouse_up_out(MouseButton::Left, cx.listener(done))
}
