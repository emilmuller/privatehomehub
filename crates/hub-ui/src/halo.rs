//! A soft light in many colors around the field where somebody asks the assistant for something, so that it looks alive
//! and is found at once.

use std::f32::consts::{PI, TAU};

use gpui_kit::prelude::*;
use gpui_kit::{Bounds, BoxShadow, Corners, Hsla, Pixels, Point, canvas, hsla, point, px, size};

use crate::{ActiveStyle, motion::mix};

/// The colors one after the other, as hue, saturation and lightness. The last one goes over into the first. From the
/// yellow it goes back the same way, because the other one leads through green.
const COLORS: [(f32, f32, f32); 7] = [
    (0.54, 0.88, 0.62),
    (0.61, 0.88, 0.62),
    (0.74, 0.82, 0.67),
    (0.91, 0.82, 0.68),
    (0.09, 0.96, 0.62),
    (0.95, 0.82, 0.68),
    (0.77, 0.82, 0.67),
];
/// Between two lights. They melt into each other.
const STEP: f32 = 22.;
/// How large each of them is, and how far it reaches.
const LIGHT: f32 = 18.;
const BLUR: f32 = 17.;

/// Goes into a `relative()` element with these corners, before what the element is drawn on. `light` is how much there is
/// of it, from 0 to 1, and `turn` how far the colors went around.
pub fn halo(radius: Pixels, light: f32, turn: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            if light <= 0. {
                return;
            }
            // On something light, the same colors look like dirt unless there is less of them.
            let strength = light * if cx.style().dark { 0.6 } else { 0.5 };
            let around = Around::new(bounds, radius);
            let count = (around.length() / STEP).ceil().max(1.) as usize;
            for index in 0..count {
                let share = index as f32 / count as f32;
                let place = Bounds::centered_at(around.at(share), size(px(LIGHT), px(LIGHT)));
                let shadow =
                    BoxShadow::new(px(0.), px(0.), color(share + turn).opacity(strength)).blur_radius(px(BLUR));
                window.paint_drop_shadows(place, Corners::all(px(LIGHT / 2.)), &[shadow]);
            }
        },
    )
    .absolute()
    .inset_0()
}

fn color(at: f32) -> Hsla {
    let at = at.rem_euclid(1.) * COLORS.len() as f32;
    let (a, b) = (COLORS[at as usize % COLORS.len()], COLORS[(at as usize + 1) % COLORS.len()]);
    let share = at.fract();
    // The shorter way around the circle of hues.
    let way = (b.0 - a.0 + 0.5).rem_euclid(1.) - 0.5;
    hsla((a.0 + way * share).rem_euclid(1.), mix(a.1, b.1, share), mix(a.2, b.2, share), 1.)
}

/// The edge of something with round corners, clockwise from the left end of its upper side.
struct Around {
    corner: Point<Pixels>,
    /// Between the corners.
    width: f32,
    height: f32,
    radius: f32,
}

impl Around {
    fn new(bounds: Bounds<Pixels>, radius: Pixels) -> Self {
        let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
        let radius = radius.as_f32().min(width / 2.).min(height / 2.);
        Self { corner: bounds.origin, width: width - 2. * radius, height: height - 2. * radius, radius }
    }

    fn length(&self) -> f32 {
        2. * (self.width + self.height) + TAU * self.radius
    }

    fn at(&self, share: f32) -> Point<Pixels> {
        let Self { width, height, radius, .. } = *self;
        let bend = PI / 2. * radius;
        let mut left = share.rem_euclid(1.) * self.length();
        let mut place = (radius, 0.);
        // Each side, and the bend after it around its middle.
        let sides = [
            (width, (1., 0.), (radius + width, radius), -PI / 2.),
            (height, (0., 1.), (radius + width, radius + height), 0.),
            (width, (-1., 0.), (radius, radius + height), PI / 2.),
            (height, (0., -1.), (radius, radius), PI),
        ];
        for (long, way, middle, from) in sides {
            if left <= long {
                place = (place.0 + way.0 * left, place.1 + way.1 * left);
                break;
            }
            left -= long;
            let turned = from + (left / bend.max(f32::EPSILON)).min(1.) * PI / 2.;
            place = (middle.0 + radius * turned.cos(), middle.1 + radius * turned.sin());
            if left <= bend {
                break;
            }
            left -= bend;
        }
        self.corner + point(px(place.0), px(place.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_all_the_way_around() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(50.)));
        let around = Around::new(bounds, px(25.));
        let at = |share: f32| {
            let place = around.at(share);
            ((place.x.as_f32() - 10.).round(), (place.y.as_f32() - 20.).round())
        };
        assert_eq!(at(0.), (25., 0.));
        // Half of the way later it's on the other side.
        assert_eq!(at(0.5), (175., 50.));
        // Nowhere does it jump, also not from the end to the beginning.
        let steps = 400;
        let far = around.length() / steps as f32 * 1.05;
        for step in 0..steps {
            let (a, b) = (around.at(step as f32 / 400.), around.at((step + 1) as f32 / 400.));
            assert!((b.x - a.x).as_f32().hypot((b.y - a.y).as_f32()) <= far, "at {step}");
        }
    }

    #[test]
    fn colors_go_over_into_each_other() {
        for step in 0..100 {
            let (a, b) = (color(step as f32 / 100.), color((step + 1) as f32 / 100.));
            let turned = (a.h - b.h).abs().min(1. - (a.h - b.h).abs());
            assert!(turned < 0.06 && (a.l - b.l).abs() < 0.05, "at {step}");
        }
    }
}
