//! What the charts draw alike: a line through values that is level at each of them, the numbers that keep clear of it,
//! and the line at zero degrees.

use std::ops::Range;

use gpui_kit::{Bounds, PathBuilder, Pixels, Point, Window, fill, point, px, size, white};
use hub_ui::{high, pt};

/// Half as wide as the widest number, with a little air.
fn reach() -> f32 {
    pt(16.).into()
}

/// Where a number over a line begins and ends, down from what [`farthest`] says.
pub fn over() -> Range<f32> {
    let top = 1. - f32::from(high(24.));
    top..top + f32::from(high(18.))
}

/// The same for a number under it.
pub fn under() -> Range<f32> {
    3. ..3. + f32::from(high(18.))
}

/// Draws on from the first of the points to the last.
pub fn along(path: &mut PathBuilder, points: &[Point<Pixels>]) {
    for pair in points.windows(2) {
        let half = (pair[1].x - pair[0].x) / 2.;
        path.cubic_bezier_to(pair[1], point(pair[0].x + half, pair[0].y), point(pair[1].x - half, pair[1].y));
    }
}

/// A steep line is already higher or lower beside its point. This is how far up it comes over the width of a number
/// with `f32::min`, and how far down with `f32::max`. The points have their places across in pixels.
pub fn farthest(points: &[(f32, f32)], at: usize, farther: fn(f32, f32) -> f32) -> f32 {
    let (across, here) = points[at];
    let neighbors = [at.checked_sub(1), Some(at + 1)].into_iter().flatten().filter_map(|at| points.get(at));
    neighbors
        .map(|(next, there)| here + (there - here) * eased((reach() / (next - across).abs()).min(1.)))
        .fold(here, farther)
}

/// How much of the way up or down [`along`] has gone after so much of the way across, both from 0 to 1.
fn eased(across: f32) -> f32 {
    let (mut before, mut after) = (0_f32, 1_f32);
    for _ in 0..12 {
        let t = (before + after) / 2.;
        if 1.5 * t * (1. - t) + t.powi(3) < across { before = t } else { after = t }
    }
    let t = (before + after) / 2.;
    t * t * (3. - 2. * t)
}

/// The line at zero degrees, so far down. It leaves room for the numbers that lie on it, whose middles are at `numbers`.
pub fn freezing(bounds: Bounds<Pixels>, down: f32, numbers: &[f32], window: &mut Window) {
    let (y, reach) = (bounds.top() + px(down), px(reach()));
    if y <= bounds.top() || y >= bounds.bottom() {
        return;
    }
    let mut from = bounds.left();
    let middles = numbers.iter().map(|across| bounds.left() + px(*across));
    for middle in middles.chain([bounds.right() + reach]) {
        if middle - reach > from {
            let piece = Bounds { origin: point(from, y), size: size(middle - reach - from, px(1.)) };
            window.paint_quad(fill(piece, white().opacity(0.14)));
        }
        from = from.max(middle + reach);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_level_at_its_points() {
        for (across, up) in [(0., 0.), (0.1, 0.015), (0.5, 0.5), (0.9, 0.985), (1., 1.)] {
            assert!((eased(across) - up).abs() < 0.002, "{across}: {}", eased(across));
        }
    }

    #[test]
    fn a_number_keeps_clear_of_a_steep_line() {
        let points = [(0., 50.), (40., 40.), (80., 0.)];
        assert!((farthest(&points, 1, f32::min) - 25.).abs() < 4.);
        assert!((farthest(&points, 1, f32::max) - 43.).abs() < 1.5);
        // At a peak, nothing is in its way.
        assert_eq!(farthest(&points, 2, f32::min), 0.);
    }
}
