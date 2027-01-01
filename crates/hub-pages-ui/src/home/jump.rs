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

    /// A recording of the Dock, in which it is 68 from one icon to the next. When each new picture was there, in
    /// milliseconds since the jump began, and how high the icon was in it.
    const NEWS: [&[u16]; 2] = [
        &[
            18, 35, 51, 68, 85, 101, 118, 135, 151, 168, 185, 201, 218, 235, 285, 301, 318, 335, 351, 368, 385, 401,
            418, 435, 451, 468, 485, 501, 518, 535, 551, 568, 585, 601, 618, 635, 651, 701, 718, 735, 751, 768, 785,
            801, 818, 851, 868, 885, 901, 918, 968, 985, 1001, 1018,
        ],
        &[
            12, 17, 25, 29, 36, 43, 49, 54, 56, 60, 64, 65, 67, 68, 67, 65, 64, 61, 57, 55, 47, 44, 41, 33, 25, 16, 12,
            1, 8, 11, 17, 23, 25, 29, 31, 32, 34, 33, 30, 29, 25, 20, 17, 11, 4, 7, 11, 13, 15, 17, 16, 14, 11, 6,
        ],
    ];
    const OPENS: [&[u16]; 2] = [
        &[
            39, 56, 72, 89, 106, 122, 139, 156, 189, 206, 222, 272, 306, 389, 439, 472, 522, 539, 556, 572, 589, 606,
            622, 639, 656, 672,
        ],
        &[3, 5, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 17, 16, 15, 14, 13, 12, 11, 9, 8, 7, 5, 4, 2],
    ];

    /// The recording has whole points, and a picture can be shown a little later than it was meant for.
    #[test]
    fn it_jumps_as_in_the_dock_of_a_mac() {
        for (why, measured, exact) in [(Why::News, NEWS, 3.), (Why::Opens, OPENS, 1.)] {
            let [times, heights] = measured;
            for (&millis, &high) in times.iter().zip(heights) {
                let height = why.height(Duration::from_millis(millis.into())).unwrap_or_default() * 68.;
                let off = height - f32::from(high);
                assert!(off.abs() < exact, "{why:?}: {height} instead of {high} after {millis} ms");
            }
        }
        assert_eq!(Why::News.height(Duration::from_millis(1047)), None);
    }
}
