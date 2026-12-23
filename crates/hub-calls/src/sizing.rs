//! How large pictures are, while the room for them changes all the time.
//!
//! Each new size begins with a whole picture, which is large, and everybody sees the change. So it happens as rarely as
//! possible, except in the beginning: a line needs a moment to find out how much fits through, and nobody should look at
//! a soft picture for longer than that.

use std::time::{Duration, Instant};

use hub_video::{Coding, Shape};

/// How soon pictures may grow in the beginning, and after they once had to become smaller.
const SOON: Duration = Duration::from_millis(250);
const LATER: Duration = Duration::from_secs(3);

pub struct Sizing {
    now: Option<(Shape, Instant)>,
    pause: Duration,
}

impl Default for Sizing {
    fn default() -> Self {
        Self { now: None, pause: SOON }
    }
}

impl Sizing {
    /// The best shape for so many bits a second, no larger than `most` says for them. It stays the same
    /// if the change is not worth it.
    pub fn choose(&mut self, at: Instant, most: impl Fn(u32) -> Shape, coding: Coding, bits: u32) -> Shape {
        let fits = |bits| most(bits).fitting(coding, bits);
        let best = fits(bits);
        let Some((now, since)) = self.now else { return self.take(at, best) };
        // Another window or another way of holding the camera, and not just another size of the same picture.
        let is_other = best.width.abs_diff(now.width * best.height / now.height) > 4 || now.height > most(bits).height;
        if is_other {
            return self.take(at, best);
        }
        if is_less(best, now) {
            // For a little less room, a picture that is not quite as good is better than one that jumps.
            if !is_less(fits(bits.saturating_add(bits / 3)), now) {
                return now;
            }
            self.pause = LATER;
            return self.take(at, best);
        }
        if best == now || at < since + self.pause { now } else { self.take(at, best) }
    }

    fn take(&mut self, at: Instant, shape: Shape) -> Shape {
        self.now = Some((shape, at));
        shape
    }
}

fn is_less(one: Shape, other: Shape) -> bool {
    one.height < other.height || one.height == other.height && one.pace < other.pace
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAMERA: Shape = Shape { width: 1920, height: 1080, pace: 30 };

    #[test]
    fn grows_at_once_and_does_not_flicker() {
        let (begin, mut sizing) = (Instant::now(), Sizing::default());
        let mut choose = |ms: u64, share: f64| {
            let bits = f64::from(CAMERA.enough(Coding::H264)) / 4. * share;
            sizing.choose(begin + Duration::from_millis(ms), |_| CAMERA, Coding::H264, bits as u32).height
        };
        assert!(choose(0, 0.3) < 720);
        // The line found more room.
        assert_eq!(choose(300, 1.1), 1080);
        // It measures a little less every now and then.
        assert_eq!(choose(400, 0.85), 1080);
        assert_eq!(choose(500, 1.1), 1080);
        // Now it is much less, and what comes back too early may go again.
        let small = choose(600, 0.4);
        assert!(small < 1080);
        assert_eq!(choose(1500, 1.1), small);
        assert_eq!(choose(3700, 1.1), 1080);
    }
}
