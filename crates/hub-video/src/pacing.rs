//! How much to ask of a compressor that was made for one pace and gets fewer pictures.
//!
//! Making another one for each pace would be simple, but each begins with a whole picture, which is less sharp than the
//! others, and people see that. Most compressors give each picture its share of a second at the pace they were made for,
//! whatever the clock says. With half as many pictures, they have to be told twice as many bits a second. Others do look
//! at the clock, and would then use twice as much as there is. This finds out which of them it is.

use std::time::Duration;

/// How long to look at what comes out before saying anything about it.
const LOOKS: Duration = Duration::from_secs(1);

pub struct Pacing {
    made_for: u32,
    pace: u32,
    bits: u32,
    /// What the compressor was told last.
    told: u32,
    by_clock: bool,
    /// When this began to look, and the bits since then.
    seen: Option<(Duration, u64)>,
}

impl Pacing {
    /// For a compressor that was made for this pace and this many bits a second.
    pub fn new(pace: u32, bits: u32) -> Self {
        let made_for = pace.max(1);
        Self { made_for, pace: made_for, bits, told: bits, by_clock: false, seen: None }
    }

    /// From the next picture on, there are `pace` of them and `bits` a second. Returns what to tell the compressor if
    /// that is worth it.
    pub fn tune(&mut self, pace: u32, bits: u32) -> Option<u32> {
        let pace = pace.clamp(1, self.made_for);
        if pace != self.pace || bits.abs_diff(self.bits) > self.bits / 10 {
            self.seen = None;
        }
        (self.pace, self.bits) = (pace, bits);
        let tell = if self.by_clock { bits } else { (f64::from(bits) * self.ratio()) as u32 };
        if tell.abs_diff(self.told) < self.told / 50 {
            return None;
        }
        self.told = tell;
        Some(tell)
    }

    fn ratio(&self) -> f64 {
        f64::from(self.made_for) / f64::from(self.pace)
    }

    /// A picture came out.
    pub fn made(&mut self, at: Duration, bytes: usize) {
        if self.by_clock || self.pace == self.made_for {
            return;
        }
        let (since, bits) = self.seen.get_or_insert((at, 0));
        *bits += bytes as u64 * 8;
        let took = at.saturating_sub(*since);
        if took < LOOKS {
            return;
        }
        let used = *bits as f64 / took.as_secs_f64();
        self.by_clock = used > f64::from(self.bits) * (1.0 + self.ratio()) / 2.0;
        self.seen = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds of a compressor. Returns the bits a second that came out in the second one.
    fn work(by_clock: bool, pace: u32, bits: u32) -> u32 {
        let (mut pacing, mut told, mut used) = (Pacing::new(60, bits), bits, 0);
        for n in 0..pace * 2 + 1 {
            told = pacing.tune(pace, bits).unwrap_or(told);
            let each = told / if by_clock { pace } else { 60 };
            pacing.made(Duration::from_secs(1) * n / pace, each as usize / 8);
            if n > pace {
                used += each;
            }
        }
        used
    }

    #[test]
    fn uses_what_there_is_at_every_pace() {
        for by_clock in [false, true] {
            for pace in [10, 20, 30, 60] {
                let used = work(by_clock, pace, 2_000_000);
                assert!(used.abs_diff(2_000_000) < 150_000, "{used} at {pace}, by the clock: {by_clock}");
            }
        }
    }

    #[test]
    fn says_nothing_new_when_hardly_anything_changed() {
        let mut pacing = Pacing::new(60, 1_000_000);
        assert_eq!(pacing.tune(60, 1_010_000), None);
        assert_eq!(pacing.tune(30, 1_000_000), Some(2_000_000));
        assert_eq!(pacing.tune(30, 1_010_000), None);
        assert_eq!(pacing.tune(60, 2_000_000), None, "each picture is as large as before");
    }
}
