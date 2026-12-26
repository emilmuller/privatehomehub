//! Taking an event to another day or time. It stays under the pointer where it was grabbed.

use std::cell::Cell;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, DragMoveEvent, Pixels, Point, Render, SharedString, Stateful, WeakEntity, Window, div, px,
};
use hub_client::protocol::calendar::{Occurrence, When};
use hub_ui::{ActiveStyle, Picture, Settling, StyledText, settling};
use jiff::{
    ToSpan, Unit,
    civil::{Date, DateTime},
    tz::TimeZone,
};

use crate::{
    page::CalendarPage,
    pull::{STEP, minute},
    tint::Tint,
    week::{hour_high, labels},
};

const DAY: i64 = 24 * 60;

/// An event on its way.
pub struct Dragged {
    pub occurrence: Occurrence,
    /// How many minutes after its start it was grabbed.
    grab: Cell<i64>,
}

impl Dragged {
    pub fn new(occurrence: Occurrence) -> Self {
        Self { occurrence, grab: Cell::new(0) }
    }

    pub fn grabbed(&self, minutes_after_start: i64) {
        self.grab.set(minutes_after_start);
    }

    fn start(&self, zone: &TimeZone) -> DateTime {
        zone.to_datetime(self.occurrence.starts_at)
    }

    fn lasts_days(&self) -> bool {
        matches!(self.occurrence.when, When::Days { .. })
    }

    /// When it starts if the spot where it was grabbed goes to this day. The time stays.
    pub fn start_on(&self, day: Date, zone: &TimeZone) -> DateTime {
        let start = self.start(zone);
        let grabbed = start.saturating_add(self.grab.get().minutes()).date();
        start.saturating_add(day - grabbed)
    }

    /// When it starts if the spot where it was grabbed goes to this moment. It moves in steps, so that an event at
    /// twenty past stays at twenty past.
    fn start_at(&self, to: DateTime, zone: &TimeZone) -> DateTime {
        if self.lasts_days() {
            return self.start_on(to.date(), zone);
        }
        let start = self.start(zone);
        let grabbed = start.saturating_add(self.grab.get().minutes());
        let by = (to - grabbed).total((Unit::Minute, jiff::SpanRelativeTo::days_are_24_hours())).unwrap_or_default();
        start.saturating_add(((by / STEP as f64).round() as i64 * STEP).minutes())
    }
}

/// What is under the pointer while it is on its way.
pub struct Ghost {
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub tint: Tint,
    pub page: WeakEntity<CalendarPage>,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Between the hours it is already drawn where it will be.
        if self.page.upgrade().is_some_and(|page| page.read(cx).landing.is_some()) {
            return div();
        }
        let style = cx.style();
        div()
            .max_w(px(220.))
            .px(px(10.))
            .py(px(5.))
            .rounded(style.metrics.control_radius)
            .bg(self.tint.solid)
            .shadow_lg()
            .text_caption(&style)
            .text_color(self.tint.on_solid)
            .flex()
            .items_center()
            .gap(px(5.))
            .children(self.icon.as_ref().map(|icon| Picture::new(icon).size(px(14.))))
            .child(div().min_w_0().truncate().child(self.title.clone()))
    }
}

/// Where an event would be if it were let go now.
#[derive(Clone, PartialEq)]
pub struct Landing {
    pub from: DateTime,
    pub to: DateTime,
    pub lasts_days: bool,
    /// None for an event that has no name yet.
    pub title: Option<SharedString>,
}

impl CalendarPage {
    /// Lets the events on this page glide to where they are now. `keys` are those of `shown`.
    pub fn settling<'a>(
        &self,
        shown: impl IntoIterator<Item = &'a Occurrence>,
        keys: &[u64],
        window: &mut Window,
        cx: &mut App,
    ) -> Settling {
        let spots = settling("spots", (self.view as usize, self.range().0), window, cx);
        let dropped = self.dropped.take().and_then(|(dropped, pointer)| {
            let is_it = |it: &Occurrence| {
                (it.event, it.original, &it.title) == (dropped.event, dropped.original, &dropped.title)
            };
            Some((keys[shown.into_iter().position(is_it)?], pointer))
        });
        match dropped {
            Some((key, pointer)) => spots.dropped(key, pointer),
            None => spots,
        }
    }

    /// The moment under the pointer in the week or the day.
    fn moment_at(&self, pointer: Point<Pixels>) -> Option<DateTime> {
        let shown = self.hours.bounds();
        if !shown.contains(&pointer) {
            return None;
        }
        let (from, to) = self.range();
        let days = (to - from).get_days();
        let across = f32::from(pointer.x - shown.left()) - labels(self);
        let column = (across / (f32::from(shown.size.width) - labels(self)) * days as f32).floor() as i32;
        let down = f32::from(pointer.y - shown.top() - self.hours.offset().y);
        let minutes = (down / hour_high() * 60.).round() as i64;
        (0..days).contains(&column).then(|| minute(crate::words::days_after(from, column), minutes.clamp(0, DAY - 1)))
    }

    fn landing(&self, dragged: &Dragged, pointer: Point<Pixels>) -> Option<Landing> {
        let from = dragged.start_at(self.moment_at(pointer)?, &self.zone);
        let o = &dragged.occurrence;
        let length = self.zone.to_datetime(o.ends_at) - self.zone.to_datetime(o.starts_at);
        Some(Landing {
            from,
            to: from.saturating_add(length),
            lasts_days: dragged.lasts_days(),
            title: Some(o.title.clone().into()),
        })
    }

    fn drag_to(&mut self, landing: Option<Landing>, cx: &mut Context<Self>) {
        if self.landing != landing {
            self.landing = landing;
            cx.notify();
        }
    }
}

/// Lets events be dropped between the hours, and shows where they will be.
pub fn take(hours: Stateful<gpui_kit::Div>, cx: &mut Context<CalendarPage>) -> Stateful<gpui_kit::Div> {
    hours
        .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Dragged>, _, cx| {
            let landing = this.landing(event.drag(cx), event.event.position);
            this.drag_to(landing, cx);
        }))
        .on_drop(cx.listener(|this, dragged: &Dragged, window, cx| {
            this.drag_to(None, cx);
            if let Some(landing) = this.landing(dragged, window.mouse_position()) {
                this.dropped.set(Some((dragged.occurrence.clone(), None)));
                this.move_to(&dragged.occurrence, landing.from, window, cx);
            }
        }))
}

/// How many minutes after its start something is grabbed that is drawn over whole days: `x` from the left of a part
/// that begins on `drawn_from`.
pub fn grab_in_days(first: Date, drawn_from: Date, x: Pixels, day_width: f32) -> i64 {
    let days = (drawn_from - first).get_days().max(0);
    (i64::from(days) + (f32::from(x) / day_width.max(1.)).floor() as i64) * DAY
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Something in Paris from one moment to another.
    pub fn event(start: &str, end: &str) -> Occurrence {
        let there = |moment: &str| {
            let zone = TimeZone::get("Europe/Paris").unwrap();
            zone.to_datetime(moment.parse().unwrap())
        };
        let when =
            When::Times { start: there(start), end: there(end), time_zone: "Europe/Paris".into(), end_time_zone: None };
        let event = serde_json::json!({
            "calendar": uuid::Uuid::nil(), "event": null, "title": "Dentist", "when": when, "starts_at": start,
            "ends_at": end, "busy": true, "status": "confirmed",
        });
        serde_json::from_value(event).unwrap()
    }

    #[test]
    fn stays_where_it_was_grabbed() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        // From 10:20 to 11:20, grabbed in the middle.
        let dragged = Dragged::new(event("2026-12-22T09:20:00Z", "2026-12-22T10:20:00Z"));
        dragged.grabbed(30);
        let to = |to: &str| dragged.start_at(to.parse().unwrap(), &zone).to_string();
        assert_eq!(to("2026-12-22T10:50"), "2026-12-22T10:20:00");
        assert_eq!(to("2026-12-22T08:52"), "2026-12-22T08:20:00");
        assert_eq!(to("2026-12-24T11:05"), "2026-12-24T10:35:00");
        assert_eq!(dragged.start_on("2026-12-25".parse().unwrap(), &zone).to_string(), "2026-12-25T10:20:00");
    }

    #[test]
    fn a_holiday_is_grabbed_on_one_of_its_days() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let mut holiday = event("2026-12-20T23:00:00Z", "2026-12-25T23:00:00Z");
        let day = |day: &str| -> Date { day.parse().unwrap() };
        holiday.when = When::Days { first: day("2026-12-21"), last: day("2026-12-25") };
        let dragged = Dragged::new(holiday);
        // Drawn from Tuesday on, and grabbed in the second column of that.
        dragged.grabbed(grab_in_days(day("2026-12-21"), day("2026-12-22"), px(130.), 100.));
        assert_eq!(dragged.start_on(day("2026-12-24"), &zone).date(), day("2026-12-22"));
        assert_eq!(dragged.start_at("2026-12-23T15:00".parse().unwrap(), &zone).date(), day("2026-12-21"));
    }
}
