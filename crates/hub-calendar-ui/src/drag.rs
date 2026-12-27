//! Taking an event to another day or time. It stays under the pointer where it was grabbed.

use std::cell::Cell;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, DragMoveEvent, Pixels, Point, Render, SharedString, Stateful, WeakEntity, Window, div, px,
};
use hub_client::protocol::calendar::Occurrence;
use hub_ui::{ActiveStyle, Picture, Settling, StyledText, settling};
use hub_views::calendar::moving::{self, DAY, lasts_days, minute, start_at};
use jiff::{
    civil::{Date, DateTime},
    tz::TimeZone,
};

use crate::{
    page::CalendarPage,
    tint::Tint,
    week::{hour_high, labels},
};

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

    /// When it starts if it is let go over this day. The time stays.
    pub fn start_on(&self, day: Date, zone: &TimeZone) -> DateTime {
        moving::start_on(&self.occurrence, self.grab.get(), day, zone)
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
        let spots = settling("spots", (self.view as usize, self.range().0), window, cx).in_lanes();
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
        let o = &dragged.occurrence;
        let from = start_at(o, dragged.grab.get(), self.moment_at(pointer)?, &self.zone);
        let length = self.zone.to_datetime(o.ends_at) - self.zone.to_datetime(o.starts_at);
        Some(Landing {
            from,
            to: from.saturating_add(length),
            lasts_days: lasts_days(o),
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
    moving::grab_in_days(first, drawn_from, (f32::from(x) / day_width.max(1.)).floor() as i64)
}
