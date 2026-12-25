//! Springs that a view works out before it draws anything, for many things that move together, such as the icons on a bar.
//! They keep their speed when they are sent somewhere else on the way, so nothing ever stops or jumps. An element that
//! moves alone uses `with_spring` instead.

use std::time::Instant;

use gpui_kit::{App, SpringConfig, SpringState, Window};

/// A value that moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring(SpringState);

impl Spring {
    pub const fn at(position: f32) -> Self {
        Self(SpringState { position, velocity: 0. })
    }

    pub fn now(self) -> f32 {
        self.0.position
    }

    /// Gives it a push. `speed` is how far it would go in a second.
    pub fn push(&mut self, speed: f32) {
        self.0.velocity += speed;
    }
}

/// The time between two pictures, for all springs of a view. Call [`Self::begin`], then [`Self::send`] for each of them,
/// and [`Self::end`] with what came out.
#[derive(Default)]
pub struct Springs {
    /// When the last picture was, while something moves.
    at: Option<Instant>,
    since: f32,
    moves: bool,
    is_still: bool,
}

impl Springs {
    pub fn begin(&mut self, cx: &App) {
        self.begin_at(Instant::now(), cx.reduce_motion());
    }

    fn begin_at(&mut self, now: Instant, is_still: bool) {
        // What rested until now begins to move with the next picture. After a picture that took long it goes on slowly,
        // and does not jump.
        self.since = self.at.map_or(0., |at| now.duration_since(at).as_secs_f32().min(0.05));
        (self.at, self.moves, self.is_still) = (Some(now), false, is_still);
    }

    /// How many seconds have gone by.
    pub fn since(&self) -> f32 {
        self.since
    }

    /// Whether people see no animations. Then everything is where it goes.
    pub fn is_still(&self) -> bool {
        self.is_still
    }

    /// Lets it go on toward `to`. It rests once it is as `near` as that.
    pub fn send(&mut self, spring: &mut Spring, to: f32, config: SpringConfig, near: f32) -> f32 {
        if !self.is_still {
            spring.0 = config.step(spring.0, to, self.since);
        }
        if self.is_still || config.is_settled(spring.0, to, near) {
            *spring = Spring::at(to);
        } else {
            self.moves = true;
        }
        spring.now()
    }

    /// There will be another picture, whatever the springs do. For what waits for its turn.
    pub fn go_on(&mut self) {
        self.moves = true;
    }

    /// Has the view drawn again if something still moves.
    pub fn end(&mut self, window: &Window) {
        if self.settle() {
            window.request_animation_frame();
        }
    }

    fn settle(&mut self) -> bool {
        if !self.moves {
            self.at = None;
        }
        self.moves
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const SPRING: SpringConfig = SpringConfig::new(300., 28., 1.);

    #[test]
    fn it_begins_where_it_was_and_rests_where_it_goes() {
        let (mut springs, mut spring) = (Springs::default(), Spring::at(0.));
        let mut now = Instant::now();
        let mut places = Vec::new();
        for _ in 0..200 {
            springs.begin_at(now, false);
            places.push(springs.send(&mut spring, 100., SPRING, 0.1));
            if !springs.settle() {
                break;
            }
            now += Duration::from_millis(16);
        }
        assert_eq!(places[0], 0.);
        assert!(places[1] > 0. && places[1] < 20., "{}", places[1]);
        assert_eq!(places.last(), Some(&100.));
        // A long time later it begins where it is again.
        springs.begin_at(now + Duration::from_secs(9), false);
        assert_eq!(springs.send(&mut spring, 0., SPRING, 0.1), 100.);
    }

    #[test]
    fn nothing_moves_for_people_who_want_no_animations() {
        let (mut springs, mut spring) = (Springs::default(), Spring::at(0.));
        spring.push(500.);
        springs.begin_at(Instant::now(), true);
        assert_eq!(springs.send(&mut spring, 7., SPRING, 0.1), 7.);
        assert!(!springs.settle());
    }
}
