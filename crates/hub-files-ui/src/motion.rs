use std::time::{Duration, Instant};

use gpui_kit::{App, ElementId, Window};

/// Something that goes from 0 to 1 once: quick at first, then settling.
#[derive(Debug, Clone, Copy)]
pub struct Rise {
    start: Instant,
    duration: Duration,
}

impl Rise {
    pub fn now(milliseconds: u64) -> Self {
        Self { start: Instant::now(), duration: Duration::from_millis(milliseconds) }
    }

    /// Where it is. Has the view drawn again as long as it moves. People who prefer less motion see the end at once.
    pub fn at(&self, window: &Window, cx: &App) -> f32 {
        let share = self.start.elapsed().as_secs_f32() / self.duration.as_secs_f32();
        if share >= 1.0 || cx.reduce_motion() {
            return 1.0;
        }
        window.request_animation_frame();
        1.0 - (1.0 - share).powi(4)
    }

    pub fn is_over(&self, cx: &App) -> bool {
        cx.reduce_motion() || self.start.elapsed() >= self.duration
    }
}

/// A value that glides to wherever it is sent, from wherever it is.
#[derive(Debug, Clone, Copy)]
pub struct Glide {
    from: f32,
    to: f32,
    rise: Rise,
}

impl Glide {
    pub fn still(value: f32) -> Self {
        Self { from: value, to: value, rise: Rise { start: Instant::now(), duration: Duration::ZERO } }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn send(&mut self, to: f32, milliseconds: u64, window: &Window, cx: &App) {
        if self.to != to {
            *self = Self { from: self.at(window, cx), to, rise: Rise::now(milliseconds) };
        }
    }

    pub fn at(&self, window: &Window, cx: &App) -> f32 {
        if self.from == self.to { self.to } else { mix(self.from, self.to, self.rise.at(window, cx)) }
    }
}

pub fn mix(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

/// Follows a target with a spring and gives its current value. For what is worked out before anything is drawn. An
/// element that can wait uses `with_spring` instead.
pub fn spring(id: impl Into<ElementId>, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    let glide = window.use_keyed_state((id.into(), "spring"), cx, |_, _| Glide::still(target));
    let mut now = *glide.read(cx);
    if now.target() != target {
        now.send(target, 240, window, cx);
        // Changing it with `update` would draw the view once more for nothing.
        glide.update(cx, |glide, _| *glide = now);
    }
    now.at(window, cx)
}
