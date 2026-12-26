// Added for Private Home Hub.
//! When the words about something come, and how they go ([`App::set_tooltip_times`]).

use crate::{AnyElement, App, Glide, GlobalElementId, IntoElement as _, Pose, Window, posed};
use gpui_scheduler::Instant;
use std::time::Duration;

/// See [`App::set_tooltip_times`].
#[derive(Clone, Copy, Debug)]
pub struct TooltipTimes {
    /// How long the pointer rests on something before its words are there.
    pub comes_after: Duration,
    /// The same for the next thing, while the last words are still there or have only just gone.
    pub others_after: Duration,
    /// How long after the last words that is.
    pub others_within: Duration,
    /// How they fade once the pointer leaves. A press takes them away at once.
    pub goes: Glide,
}

impl Default for TooltipTimes {
    fn default() -> Self {
        Self {
            comes_after: Duration::from_millis(500),
            others_after: Duration::from_millis(500),
            others_within: Duration::ZERO,
            goes: Glide::AtOnce,
        }
    }
}

impl App {
    /// Says for all tooltips when they come and how they go.
    pub fn set_tooltip_times(&mut self, times: TooltipTimes) {
        self.tooltip_times = times;
    }
}

/// How long to wait before a tooltip shows, unless the element has a time of its own.
pub(crate) fn delay(own: Option<Duration>, window: &Window, cx: &App) -> Duration {
    let times = cx.tooltip_times;
    let last = window.retained_state.tooltip_seen_at;
    let is_next = last.is_some_and(|last| {
        cx.background_executor()
            .now()
            .saturating_duration_since(last)
            < times.others_within
    });
    if is_next {
        return times.others_after;
    }
    own.unwrap_or(times.comes_after)
}

/// The words as they are drawn, with the way they go.
pub(crate) fn element(words: AnyElement, cx: &App) -> AnyElement {
    posed("tooltip", words)
        .goes(Pose::AWAY, cx.tooltip_times.goes)
        .into_any_element()
}

/// Notes that some words were there in this frame.
pub(crate) fn note_seen(window: &mut Window, cx: &App) {
    window.retained_state.tooltip_seen_at = Some(cx.background_executor().now());
}

/// Has the words go at once, because somebody pressed something.
pub(crate) fn drop_at_once(window: &mut Window) {
    window.retained_state.tooltip_seen_at = None;
    let whole: GlobalElementId = window.with_global_id("tooltip".into(), |id, _| id.clone());
    window.exchange_all_in(&whole);
}

/// When words were last there.
pub(crate) type SeenAt = Option<Instant>;
