//! How often to halve a picture for a blur, and which parts of it. That costs the same for a small and a large blur, and
//! however many panes there are, each part of the window is only halved once.

use crate::pane::{Pane, Step};

/// So often a picture is halved at most, which is a blur of about 100 pixels.
pub(crate) const HALVES: usize = 7;

/// How much a picture is blurred that was halved this often, as the variance in pixels. Each half looks at pixels with
/// weights of 1, 3, 3 and 1, which adds 3/4 of a pixel of the picture before. The glass then looks at it through a
/// cubic B-spline, which adds a third of a pixel of its own.
fn variance(halved: usize) -> f32 {
    match halved {
        0 => 0.,
        _ => 4_f32.powi(halved as i32) * (1. / 4. + 1. / 3.) - 1. / 4.,
    }
}

/// How often a picture has to be halved until it is blurred with this standard deviation. In between, the glass mixes
/// two of them.
pub(crate) fn halved(blur: f32) -> f32 {
    let wanted = blur.max(0.).powi(2);
    for less in 0..HALVES {
        let (from, to) = (variance(less), variance(less + 1));
        if wanted < to {
            return less as f32 + (wanted - from) / (to - from);
        }
    }
    HALVES as f32
}

/// How soft a pane is right at its edge that is blurred by `blur` where it is flat. Goes with `SOFT_AT_EDGE` in
/// `glass.wgsl`.
#[cfg(windows)]
pub(crate) fn at_edge(blur: f32) -> f32 {
    let halved = SOFT_AT_EDGE * halved(blur);
    let less = halved.floor();
    let [from, to] = [less, less + 1.].map(|times| variance(times as usize));
    (from + (to - from) * (halved - less)).sqrt()
}

#[cfg(windows)]
const SOFT_AT_EDGE: f32 = 0.5;

/// Whole pixels, as left, top, width and height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl Part {
    fn right(&self) -> u32 {
        self.left + self.width
    }

    fn bottom(&self) -> u32 {
        self.top + self.height
    }

    fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn with(&self, other: &Self) -> Self {
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        let (right, bottom) = (self.right().max(other.right()), self.bottom().max(other.bottom()));
        Self { left, top, width: right - left, height: bottom - top }
    }

    /// `more` pixels on each side, as far as there are any.
    fn wider(&self, more: u32, (width, height): (u32, u32)) -> Self {
        let (left, top) = (self.left.saturating_sub(more), self.top.saturating_sub(more));
        let (right, bottom) = ((self.right() + more).min(width), (self.bottom() + more).min(height));
        Self { left, top, width: right.saturating_sub(left), height: bottom.saturating_sub(top) }
    }

    fn halved(&self) -> Self {
        let (left, top) = (self.left / 2, self.top / 2);
        let (right, bottom) = (self.right().div_ceil(2), self.bottom().div_ceil(2));
        Self { left, top, width: right - left, height: bottom - top }
    }

    fn doubled(&self) -> Self {
        Self { left: self.left * 2, top: self.top * 2, width: self.width * 2, height: self.height * 2 }
    }
}

/// The pictures that glass is painted from, for a window of one size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Room {
    /// The window.
    pub window: (u32, u32),
    /// The same, with something added so that it can be halved without a rest.
    pub whole: (u32, u32),
}

impl Room {
    pub fn new(window: (u32, u32)) -> Self {
        let even = |length: u32| length.max(1).next_multiple_of(1 << HALVES);
        Self { window, whole: (even(window.0), even(window.1)) }
    }

    /// How large the window is once it was halved this often.
    fn filled(&self, halved: usize) -> (u32, u32) {
        let fill = |length: u32| length.div_ceil(1 << halved);
        (fill(self.window.0), fill(self.window.1))
    }

    /// What the picture that was halved so often is made from.
    pub fn step(&self, halved: usize) -> Step {
        // The first one is made from the window itself, which has nothing added.
        let from = halved - 1;
        let size = if from == 0 { self.window } else { (self.whole.0 >> from, self.whole.1 >> from) };
        let filled = self.filled(from);
        Step { size: [size.0 as f32, size.1 as f32], filled: [filled.0 as f32, filled.1 as f32] }
    }

    pub fn place(&self, mut pane: Pane) -> Pane {
        let ((wide, high), (whole_wide, whole_high)) = (self.window, self.whole);
        pane.room = [wide as f32, high as f32, whole_wide as f32, whole_high as f32];
        pane
    }

    /// Which parts of the window and of each of its halves are needed for these panes. The first ones are of the window,
    /// which has to be copied, and the others are to be halved in this order. It is empty if there is nothing to look at.
    pub fn parts(&self, panes: &[Pane]) -> Vec<Vec<Part>> {
        let halves = panes.iter().map(Pane::halves).max().unwrap_or(0).min(HALVES);
        let seen = panes.iter().filter(|pane| pane.sees_through()).filter_map(|pane| {
            let [left, top, right, bottom] = pane.sees();
            let (wide, high) = (self.window.0 as f32, self.window.1 as f32);
            let (left, top) = (left.floor().clamp(0., wide) as u32, top.floor().clamp(0., high) as u32);
            let (right, bottom) = (right.ceil().clamp(0., wide) as u32, bottom.ceil().clamp(0., high) as u32);
            let part = Part { left, top, width: right.saturating_sub(left), height: bottom.saturating_sub(top) };
            (part.area() > 0).then_some((part, pane.halves()))
        });
        let seen: Vec<_> = seen.collect();
        let mut parts = vec![Vec::new(); halves + 1];
        if seen.is_empty() {
            return Vec::new();
        }
        // The largest blur needs the smallest picture, and each picture is made from one that is a little wider.
        for halved in (0..=halves).rev() {
            let filled = self.filled(halved);
            let mut needed: Vec<Part> = Vec::new();
            for (part, most) in &seen {
                // The edge of the glass is less blurred than its middle, and looks at a larger picture.
                if halved <= *most {
                    let small = (0..halved).fold(*part, |part, _| part.halved());
                    // The spline looks at two pixels on each side.
                    needed.push(small.wider(2, filled));
                }
            }
            if let Some(smaller) = parts.get(halved + 1) {
                needed.extend(smaller.iter().map(|part: &Part| part.doubled().wider(2, filled)));
            }
            parts[halved] = together(needed);
        }
        parts
    }
}

/// Makes one of two parts wherever that is less to paint.
fn together(mut parts: Vec<Part>) -> Vec<Part> {
    let mut at = 0;
    while at < parts.len() {
        let joined = (at + 1..parts.len()).find_map(|other| {
            let whole = parts[at].with(&parts[other]);
            (whole.area() <= parts[at].area() + parts[other].area()).then_some((other, whole))
        });
        match joined {
            Some((other, whole)) => {
                parts.swap_remove(other);
                parts[at] = whole;
                // It is larger now, and may meet one that it did not before.
                at = 0;
            }
            None => at += 1,
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::{Behind, Edge, Glass, Light, Range, Shadow, Through};

    fn pane(place: [f32; 4], blur: f32) -> Pane {
        let glass = Glass {
            behind: Behind::Drawn,
            unit: 1.,
            corners: [8.; 4],
            blur,
            tint: [0.; 4],
            ground: [0.; 4],
            range: Range::Whole,
            through: Through::WHOLE,
            edge: Edge { width: 8., height: 8., base: 4., ..Edge::default() },
            outline: 0.,
            shadow: Shadow::default(),
            light: Light::default(),
        };
        Pane::new(&glass, place, [0., 0., 10_000., 10_000.], 1.)
    }

    #[test]
    fn a_larger_blur_takes_more_halves() {
        assert_eq!(halved(0.), 0.);
        assert_eq!(halved(1000.), HALVES as f32);
        let steps: Vec<_> = (0..100).map(|blur| halved(blur as f32)).collect();
        assert!(steps.is_sorted(), "{steps:?}");
        for halves in 1..HALVES {
            assert!((halved(variance(halves).sqrt()) - halves as f32).abs() < 0.001);
        }
    }

    #[test]
    fn each_half_is_made_from_something_that_is_there() {
        let room = Room::new((1283, 717));
        let panes = [pane([10., 20., 210., 80.], 20.), pane([1200., 600., 1283., 717.], 6.)];
        let parts = room.parts(&panes);
        assert_eq!(parts.len(), 6);
        for (halved, pair) in parts.windows(2).enumerate() {
            let (larger, smaller) = (&pair[0], &pair[1]);
            assert!(!smaller.is_empty());
            let filled = room.filled(halved);
            for part in smaller {
                let from = part.doubled().wider(1, filled);
                let is_there = larger.iter().any(|larger| larger.with(&from) == *larger);
                assert!(is_there, "{from:?} is missing in {larger:?}");
            }
        }
    }

    #[test]
    fn panes_far_from_each_other_leave_out_what_is_between() {
        let room = Room::new((2000, 2000));
        let panes = [pane([0., 0., 100., 100.], 2.), pane([1900., 1900., 2000., 2000.], 2.)];
        assert!(room.parts(&panes).iter().all(|parts| parts.len() == 2));
        let near = [pane([0., 0., 100., 100.], 2.), pane([104., 0., 200., 100.], 2.)];
        assert!(room.parts(&near).iter().all(|parts| parts.len() == 1));
    }

    #[test]
    fn nothing_is_painted_for_a_pane_outside() {
        assert!(Room::new((100, 100)).parts(&[pane([200., 0., 300., 100.], 8.)]).is_empty());
        assert!(Room::new((100, 100)).parts(&[]).is_empty());
    }
}
