//! Pulling over the hours: from an empty place it draws a new event, and from the end of an event it makes that longer
//! or shorter.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, MouseButton, MouseMoveEvent, Pixels, Stateful, Window, div, px, relative};
use hub_client::protocol::calendar::{Occurrence, When};
use hub_ui::{ActiveStyle, StyledText, region};
use jiff::{
    SpanRelativeTo, ToSpan, Unit,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};

use crate::{drag::Landing, page::CalendarPage, week::hour_high};

/// Everything snaps to a quarter of an hour.
pub const STEP: i64 = 15;
/// The least a new event takes, which is also what one place to click is.
const SLOT: i64 = 30;

/// What somebody is doing right now, with the button still down.
#[derive(Clone)]
pub struct Pull {
    /// The day of the column it began in.
    day: Date,
    what: What,
    /// Minutes since midnight where the pointer is. None until it moves.
    at: Option<i64>,
}

#[derive(Clone)]
enum What {
    /// The minute it began at.
    New(i64),
    End(Box<Occurrence>),
}

impl Pull {
    pub fn new_event(start: DateTime) -> Self {
        let from = i64::from(start.hour()) * 60 + i64::from(start.minute());
        Self { day: start.date(), what: What::New(from), at: None }
    }

    pub fn end_of(occurrence: &Occurrence, day: Date) -> Self {
        Self { day, what: What::End(Box::new(occurrence.clone())), at: None }
    }

    /// The new event as far as it is drawn. A single place is nothing yet, because that is just a click.
    fn drawn(&self) -> Option<(i64, i64)> {
        let (What::New(from), Some(at)) = (&self.what, self.at) else { return None };
        let (from, to) = if at < *from { (at, from + SLOT) } else { (*from, at) };
        (to - from > SLOT).then_some((from, to))
    }

    /// An event with its new end.
    fn stretched(&self, zone: &TimeZone) -> Option<(&Occurrence, Occurrence)> {
        let (What::End(before), Some(at)) = (&self.what, self.at) else { return None };
        let When::Times { start, end_time_zone, time_zone, .. } = &before.when else { return None };
        let earliest = before.starts_at.checked_add(STEP.minutes()).ok()?;
        let ends_at = zone.to_timestamp(minute(self.day, at)).ok()?.max(earliest);
        let there = TimeZone::get(end_time_zone.as_ref().unwrap_or(time_zone)).unwrap_or_else(|_| zone.clone());
        let when = When::Times {
            start: *start,
            end: there.to_datetime(ends_at),
            time_zone: time_zone.clone(),
            end_time_zone: end_time_zone.clone(),
        };
        Some((before, Occurrence { ends_at, when, ..(**before).clone() }))
    }

    /// Whether this event is the one that is getting longer or shorter.
    pub fn stretches(&self, occurrence: &Occurrence) -> bool {
        let What::End(before) = &self.what else { return false };
        self.at.is_some() && occurrence.event == before.event && occurrence.original == before.original
    }

    /// Shows an event the way it is being pulled.
    pub fn show(&self, visible: &mut [Occurrence], zone: &TimeZone) {
        let Some((before, after)) = self.stretched(zone) else { return };
        if let Some(found) = visible.iter_mut().find(|o| o.event == before.event && o.original == before.original) {
            *found = after;
        }
    }

    /// The new event in the column of its day.
    pub fn draw(&self, day: Date, cx: &Context<CalendarPage>) -> Option<AnyElement> {
        let (from, to) = self.drawn()?;
        let landing =
            Landing { from: minute(self.day, from), to: minute(self.day, to), lasts_days: false, title: None };
        landing.draw(day, cx)
    }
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

pub fn minute(day: Date, minutes: i64) -> DateTime {
    day.to_datetime(Time::midnight()).saturating_add(minutes.minutes())
}

impl CalendarPage {
    fn pull_to(&mut self, pointer: Pixels, cx: &mut Context<Self>) {
        let top = self.hours.bounds().top() + self.hours.offset().y;
        let Some(pull) = &mut self.pull else { return };
        let minutes = f32::from(pointer - top) / hour_high() * 60.;
        let at = Some(((minutes / STEP as f32).round() as i64 * STEP).clamp(0, 24 * 60));
        if pull.at != at {
            pull.at = at;
            cx.notify();
        }
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.take() else { return };
        cx.notify();
        if let Some((from, to)) = pull.drawn() {
            self.new_event_until(minute(pull.day, from), minute(pull.day, to), window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::next::tests::event;

    #[test]
    fn a_new_event_goes_both_ways() {
        let start: DateTime = "2026-12-22T10:00".parse().unwrap();
        let pulled = |at| Pull { at, ..Pull::new_event(start) }.drawn();
        assert_eq!(pulled(None), None);
        assert_eq!(pulled(Some(10 * 60 + 15)), None, "that is a click");
        assert_eq!(pulled(Some(11 * 60 + 45)), Some((600, 705)));
        assert_eq!(pulled(Some(9 * 60)), Some((540, 630)));
    }

    #[test]
    fn an_end_stays_after_the_start() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let dentist = event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z");
        let day = "2026-12-22".parse().unwrap();
        let end = |at| {
            let pull = Pull { at: Some(at), ..Pull::end_of(&dentist, day) };
            let (_, after) = pull.stretched(&zone).unwrap();
            assert_eq!(after.starts_at, dentist.starts_at);
            zone.to_datetime(after.ends_at).to_string()
        };
        assert_eq!(end(12 * 60), "2026-12-22T12:00:00");
        assert_eq!(end(24 * 60), "2026-12-23T00:00:00");
        assert_eq!(end(60), "2026-12-22T10:35:00");
    }
}
