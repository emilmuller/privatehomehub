//! How an icon on the bar jumps when something new is in it, or its window opens. The heights and times are from the Dock
//! of macOS 27, see `docs/motion.md`.

use std::time::Duration;

use gpui_kit::{App, Window};
use hub_tasks::Instant;

/// Why it jumps, and with that how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// It is somebody's own click that does it, so a small one is enough.
    Opens,
    /// Something new is there. This one has to be seen from the side of the eye.
    News,
}

/// From the ground to the ground.
struct Hop {
    /// Compared with the way from one icon to the next.
    high: f32,
    takes: Duration,
}

const fn hop(high: f32, millis: u64) -> Hop {
    Hop { high, takes: Duration::from_millis(millis) }
}

impl Why {
    /// One after the other, as a ball that nobody catches.
    const fn hops(self) -> &'static [Hop] {
        match self {
            Self::Opens => const { &[hop(0.26, 700)] },
            Self::News => const { &[hop(1., 505), hop(0.5, 328), hop(0.25, 214)] },
        }
    }

    /// How high it is after this long, or nothing once it's over.
    fn height(self, mut gone: Duration) -> Option<f32> {
        for Hop { high, takes } in self.hops() {
            if gone < *takes {
                let share = gone.div_duration_f32(*takes);
                return Some(high * 4. * share * (1. - share));
            }
            gone -= *takes;
        }
        None
    }
}

/// It jumps once, however many reasons there are while it does.
#[derive(Debug, Clone, Copy, Default)]
pub struct Jump(Option<(Why, Instant)>);

impl Jump {
    pub fn begin(&mut self, why: Why) {
        self.0.get_or_insert_with(|| (why, Instant::now()));
    }

    /// How high it is now, compared with the way from one icon to the next. Has the view drawn again until it's on the
    /// ground.
    pub fn height(&mut self, window: &Window, cx: &App) -> f32 {
        let height = self.0.filter(|_| !cx.reduce_motion()).and_then(|(why, since)| why.height(since.elapsed()));
        match height {
            Some(_) => window.request_animation_frame(),
            None => self.0 = None,
        }
        height.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a Mac has shown with a way of 68 from one icon to the next, by the milliseconds since the first picture in
    /// which the icon was in the air.
    #[test]
    fn it_jumps_as_in_the_dock_of_a_mac() {
        let at = |why: Why, millis| why.height(Duration::from_millis(millis)).unwrap_or_default() * 68.;
        for (millis, measured) in [(118, 49.), (251, 68.), (385, 44.), (501, 1.), (650, 32.), (718, 33.), (935, 17.)] {
            let height = at(Why::News, millis);
            assert!((height - measured).abs() < 4., "{height} after {millis}");
        }
        for (millis, measured) in [(88, 8.), (188, 14.), (338, 18.), (538, 13.), (655, 4.)] {
            let height = at(Why::Opens, millis);
            assert!((height - measured).abs() < 1.5, "{height} after {millis}");
        }
        assert_eq!(at(Why::News, 1047), 0.);
    }
}
