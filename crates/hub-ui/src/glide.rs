//! The wheel of a mouse turns in steps. Here each of them becomes a short glide, for everything in a window that scrolls.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, DispatchPhase, Global, HitboxBehavior, PlatformInput, Point, ScrollDelta, ScrollEvent, Window, WindowId,
    canvas, point,
};
use web_time::Instant;

/// After so many seconds, a little more than a third of the way is left. It begins fast, so that nobody waits for it.
const SETTLES: f32 = 0.05;
/// What is less than this many lines is not worth another frame.
const LEAST: f32 = 0.02;
/// After a pause between two frames, it goes on where it was and does not jump.
const LONGEST: f32 = 0.05;
const FRAME: f32 = 1. / 60.;

/// What is left of the way, in lines.
struct Glide {
    rest: Point<f32>,
    last: Option<Instant>,
}

impl Glide {
    /// Another step of the wheel. Whoever turns back does not wait for the rest of the way.
    fn add(&mut self, by: Point<f32>) {
        let add = |rest: f32, by: f32| if rest * by < 0. { by } else { rest + by };
        self.rest = point(add(self.rest.x, by.x), add(self.rest.y, by.y));
    }

    /// How far it goes in so many seconds.
    fn take(&mut self, seconds: f32) -> Point<f32> {
        let share = 1. - (-seconds / SETTLES).exp();
        let part = |rest: f32| if (rest * (1. - share)).abs() < LEAST { rest } else { rest * share };
        let part = point(part(self.rest.x), part(self.rest.y));
        self.rest = point(self.rest.x - part.x, self.rest.y - part.y);
        part
    }

    fn is_over(&self) -> bool {
        self.rest.x == 0. && self.rest.y == 0.
    }
}

#[derive(Default)]
struct Glides {
    going: HashMap<WindowId, Glide>,
    /// What comes in is a part of a glide.
    is_part: bool,
    /// Something wants this step as it is.
    is_taken: bool,
}

impl Global for Glides {}

/// Belongs into every window, as the last thing in it. Whatever makes something else of a step than to scroll says so with
/// [`takes_steps`].
pub fn glides() -> impl IntoElement {
    canvas(|_, _, _| {}, |_, (), window, _| window.on_mouse_event(begin)).absolute()
}

/// For something where a step of the wheel is one thing, such as an hour, and not a way to go. Lies in a `relative()` box
/// that listens to the wheel.
pub fn takes_steps() -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        |_, hitbox, window, _| {
            window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                    cx.default_global::<Glides>().is_taken = true;
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn begin(event: &ScrollEvent, phase: DispatchPhase, window: &mut Window, cx: &mut App) {
    if phase != DispatchPhase::Capture {
        return;
    }
    let glides = cx.default_global::<Glides>();
    let is_taken = std::mem::take(&mut glides.is_taken);
    if glides.is_part {
        return;
    }
    let id = window.window_handle().window_id();
    let step = match event.delta {
        // A touchpad sends small parts of a line, which glide by themselves.
        ScrollDelta::Lines(by) if by.x.abs().max(by.y.abs()) >= 1. => Some(by),
        _ => None,
    };
    // With a key, the wheel changes a size.
    let step = step.filter(|_| !is_taken && !event.modifiers.secondary(cx) && !cx.reduce_motion());
    let glides = cx.global_mut::<Glides>();
    let Some(by) = step else {
        glides.going.remove(&id);
        return;
    };
    let is_going = glides.going.contains_key(&id);
    glides.going.entry(id).or_insert_with(|| Glide { rest: Point::default(), last: None }).add(by);
    cx.stop_propagation();
    if !is_going {
        window.on_next_frame(go_on);
    }
}

fn go_on(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let glides = cx.default_global::<Glides>();
    let Some(glide) = glides.going.get_mut(&id) else { return };
    let now = Instant::now();
    let seconds = glide.last.replace(now).map_or(FRAME, |last| (now - last).as_secs_f32().min(LONGEST));
    let part = glide.take(seconds);
    if glide.is_over() {
        glides.going.remove(&id);
    } else {
        window.on_next_frame(go_on);
    }
    glides.is_part = true;
    let event = ScrollEvent {
        position: window.mouse_position(),
        delta: ScrollDelta::Lines(part),
        modifiers: window.modifiers(),
        ..ScrollEvent::default()
    };
    window.dispatch_event(PlatformInput::Scroll(event), cx);
    cx.global_mut::<Glides>().is_part = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn way(glide: &mut Glide) -> (f32, usize) {
        let (mut way, mut frames) = (0., 0);
        while !glide.is_over() {
            way += glide.take(FRAME).y;
            frames += 1;
        }
        (way, frames)
    }

    #[test]
    fn it_goes_as_far_as_the_step_and_is_soon_there() {
        let mut glide = Glide { rest: Point::default(), last: None };
        glide.add(point(0., -3.));
        let first = glide.take(FRAME).y;
        assert!(first < -0.7, "it has to begin at once: {first}");
        let (rest, frames) = way(&mut glide);
        assert!((first + rest + 3.).abs() < 0.001 && frames < 18, "{frames} frames");
    }

    #[test]
    fn whoever_turns_back_goes_back() {
        let mut glide = Glide { rest: point(0., -9.), last: None };
        glide.add(point(0., 3.));
        assert_eq!(glide.rest, point(0., 3.));
    }
}
