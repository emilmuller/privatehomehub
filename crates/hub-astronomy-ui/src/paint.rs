//! What there is in the sky, as shapes. Places are in pixels: from the middle to the right, and from the top.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use gpui_kit::{
    Bounds, BoxShadow, Corners, Hsla, PathBuilder, Pixels, Point, Window, fill, point, px, rgb, size, white,
};
use hub_astronomy::{Body, Direction, EARTH_RADIUS, Lens, Position, Star, View, half_width};

use crate::light::mix;

type At = (f64, f64);

/// Corners of a circle that nobody sees as corners.
const CORNERS: usize = 72;

pub enum Shape {
    Line {
        from: At,
        to: At,
        color: Hsla,
    },
    Dot {
        at: At,
        dot: Dot,
    },
    /// The sun or the moon.
    Disc {
        at: At,
        radius: f64,
        disc: Disc,
    },
    /// Shooting stars, away from a point.
    Shower {
        at: At,
        light: f32,
    },
}

#[derive(Clone, Copy)]
pub struct Dot {
    radius: f32,
    color: Hsla,
    glow: f32,
}

impl Dot {
    pub fn of(star: Star) -> Self {
        let radius = (2.3 - 0.36 * star.magnitude as f32).clamp(0.55, 2.7);
        let bright = (1.12 - 0.15 * star.magnitude as f32).clamp(0.35, 1.);
        // From blue over white to orange.
        let warm = (star.color as f32 / 1.6).clamp(0., 1.);
        let color = if warm < 0.25 {
            mix(rgb(0xbcd2ff), rgb(0xffffff), warm * 4.)
        } else {
            mix(rgb(0xffffff), rgb(0xffc58f), (warm - 0.25) / 0.75)
        };
        let glow = if star.magnitude < 1.2 { 0.5 } else { 0. };
        Self { radius, color: Hsla::from(color).opacity(bright), glow }
    }

    pub fn planet(body: Body) -> Self {
        let (radius, color) = match body {
            Body::Venus => (4.2, 0xfffbe8),
            Body::Jupiter => (3.8, 0xffeccb),
            Body::Mars => (3.2, 0xff9d6b),
            Body::Saturn => (3., 0xf7dfa4),
            _ => (2.8, 0xe6d9cf),
        };
        Self { radius, color: rgb(color).into(), glow: 0.75 }
    }

    pub fn dimmed(self, light: f32) -> Self {
        Self { color: self.color.opacity(light), ..self }
    }
}

/// How the sun or the moon looks. Lengths are in its own radius, and angles go from the right over the bottom.
#[derive(Clone)]
pub enum Disc {
    Sun {
        /// Where the moon is in front of it, and how large.
        moon: Option<(At, f64)>,
        /// The color of the moon then, which is that of the sky.
        dark: Hsla,
    },
    Moon {
        /// How much of it is lit, and on which side.
        lit: f64,
        turn: f64,
        /// The shadow of the earth.
        shadow: Option<(At, f64)>,
    },
}

/// Which way it is from one to the other in the picture, as a vector of length 1.
pub fn turned(lens: &Lens, from: Direction, to: Direction) -> At {
    let (Some(a), Some(b)) = (lens.place(from), lens.place(from.towards(to, 0.5))) else { return (1., 0.) };
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let long = x.hypot(y).max(1e-9);
    (x / long, y / long)
}

impl Disc {
    pub fn bare_sun() -> Self {
        Self::Sun { moon: None, dark: white() }
    }

    pub fn sun(sun: (Position, Direction), moon: (Position, Direction), dark: Hsla, lens: &Lens) -> Self {
        let (wide, other) = (half_width(Body::Sun, sun.0.distance), half_width(Body::Moon, moon.0.distance));
        let apart = sun.0.at.apart(moon.0.at);
        let (x, y) = turned(lens, sun.1, moon.1);
        let moon = ((x * apart / wide, y * apart / wide), other / wide);
        Self::Sun { moon: (apart < wide + other).then_some(moon), dark }
    }

    pub fn moon(view: &View, moon: (Position, Direction), sun: (Position, Direction), lens: &Lens) -> Self {
        let (x, y) = turned(lens, moon.1, sun.1);
        let lit = (1. - moon.0.at.apart(sun.0.at).cos()) / 2.;
        let shadow = shadow(view).map(|(apart, shadow, wide)| {
            // It is on the other side of the sun.
            let sun = view.moment.position(Body::Sun);
            let (x, y) = turned(lens, moon.1, view.direction(sun.at.opposite()));
            ((x * apart / wide, y * apart / wide), shadow / wide)
        });
        Self::Moon { lit, turn: y.atan2(x), shadow }
    }

    pub fn is_in_shadow(view: &View) -> bool {
        // Also shortly before and after, so that nothing appears out of nowhere.
        let moment = &view.moment;
        let (sun, moon) = (moment.position(Body::Sun), moment.position(Body::Moon));
        moon.at.apart(sun.at.opposite()).to_degrees() < 1.6
    }
}

/// How far the moon is from the middle of the shadow of the earth, how wide that is, and how wide the moon is.
fn shadow(view: &View) -> Option<(f64, f64, f64)> {
    let moment = &view.moment;
    let (sun, moon) = (moment.position(Body::Sun), moment.position(Body::Moon));
    let wide = |distance: f64| (EARTH_RADIUS / distance).asin();
    let shadow = 1.01 * wide(moon.distance) + wide(sun.distance) - half_width(Body::Sun, sun.distance);
    let (apart, moon) = (moon.at.apart(sun.at.opposite()), half_width(Body::Moon, moon.distance));
    (apart < shadow + moon).then_some((apart, shadow, moon))
}

impl Shape {
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let place = |(x, y): At| point(bounds.center().x + px(x as f32), bounds.top() + px(y as f32));
        match self {
            Self::Line { from, to, color } => line(place(*from), place(*to), 1., *color, window),
            Self::Dot { at, dot } => {
                let at = place(*at);
                if dot.glow > 0. {
                    glow(at, dot.radius, dot.radius * 3., dot.color.opacity(dot.glow), window);
                }
                circle(at, dot.radius, dot.color, window);
            }
            Self::Disc { at, radius, disc } => disc.paint(place(*at), *radius, window),
            Self::Shower { at, light } => {
                let at = place(*at);
                // Not evenly, because nothing in the sky is.
                const TRAILS: [(f32, f32, f32); 9] = [
                    (0.3, 26., 34.),
                    (1.05, 40., 22.),
                    (1.75, 22., 46.),
                    (2.4, 48., 26.),
                    (3.0, 28., 40.),
                    (3.75, 36., 52.),
                    (4.4, 24., 28.),
                    (5.1, 44., 44.),
                    (5.75, 30., 24.),
                ];
                for (turn, from, long) in TRAILS {
                    let on = |far: f32| at + point(px(turn.cos() * far), px(turn.sin() * far));
                    // Brighter towards the front.
                    const PARTS: usize = 6;
                    for part in 0..PARTS {
                        let step = |part: usize| on(from + long * part as f32 / PARTS as f32);
                        let bright = light * (0.12 + 0.88 * (part as f32 + 1.) / PARTS as f32);
                        let thick = 0.8 + 1.1 * part as f32 / PARTS as f32;
                        line(step(part), step(part + 1), thick, white().opacity(bright), window);
                    }
                    circle(on(from + long), 1.5, white().opacity(*light), window);
                }
            }
        }
    }
}

impl Disc {
    fn paint(&self, at: Point<Pixels>, radius: f64, window: &mut Window) {
        let r = radius as f32;
        let on = |(x, y): At| at + point(px((x * radius) as f32), px((y * radius) as f32));
        match self {
            Self::Sun { moon, dark } => {
                let gold = Hsla::from(rgb(0xffd257));
                let is_total = moon.is_some_and(|((x, y), wide)| x.hypot(y) + 1. <= wide);
                if is_total {
                    // Now its white crown shows, and nothing else of it.
                    glow(at, r * 1.05, r * 1.6, white().opacity(0.5), window);
                    glow(at, r * 1.04, r * 0.5, white().opacity(0.95), window);
                    return circle(at, r * 1.02, *dark, window);
                }
                glow(at, r, r * 1.6, gold.opacity(0.55), window);
                circle(at, r, gold, window);
                if let Some((moon, wide)) = moon {
                    let shape = shared((0., 0.), 1., *moon, *wide);
                    filled(shape.into_iter().map(on), *dark, window);
                }
            }
            Self::Moon { lit, turn, shadow } => {
                let cream = Hsla::from(rgb(0xf6f1df));
                let bright = if shadow.is_some() { 0.25 } else { 0.5 * *lit as f32 };
                glow(at, r, r * 1.6, cream.opacity(bright), window);
                // The dark side is not quite dark, because the earth shines on it.
                circle(at, r, Hsla::from(rgb(0x3d4766)).opacity(0.85), window);
                filled(lit_part(*lit, *turn).into_iter().map(on), cream, window);
                if let Some((shadow, wide)) = shadow {
                    let deep = (*wide - shadow.0.hypot(shadow.1) + 1.) / 2.;
                    // Only a little is dark next to the bright rest. All of it glows red.
                    let color = mix(rgb(0x4a2a2c), rgb(0xb4532f), (deep as f32 - 0.75).clamp(0., 0.25) * 4.);
                    let shape = shared((0., 0.), 1., *shadow, *wide);
                    filled(shape.into_iter().map(on), Hsla::from(color).opacity(0.94), window);
                }
            }
        }
    }
}

/// The side of the moon that is lit: half a circle, and an edge that bends in or out.
fn lit_part(lit: f64, turn: f64) -> Vec<At> {
    if lit > 0.997 {
        return (0..CORNERS).map(|step| (step as f64 / CORNERS as f64 * TAU).sin_cos()).collect();
    }
    let half = CORNERS / 2;
    let angle = |step: usize| step as f64 / half as f64 * PI - FRAC_PI_2;
    let outside = (0..=half).map(|step| (angle(step).cos(), angle(step).sin()));
    let bend = 1. - 2. * lit;
    let inside = (0..=half).rev().map(|step| (angle(step).cos() * bend, angle(step).sin()));
    let (sin, cos) = turn.sin_cos();
    outside.chain(inside).map(|(x, y)| (x * cos - y * sin, x * sin + y * cos)).collect()
}

/// Where two circles are on top of each other.
fn shared(a: At, wide_a: f64, b: At, wide_b: f64) -> Vec<At> {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let apart = x.hypot(y);
    if apart >= wide_a + wide_b {
        return vec![];
    }
    // Somewhere inside of both, on the line between their middles.
    let (first, last) = ((-wide_a).max(apart - wide_b), wide_a.min(apart + wide_b));
    let middle = (first + last) / 2.;
    let (ux, uy) = if apart > 1e-9 { (x / apart, y / apart) } else { (1., 0.) };
    let inside = (a.0 + ux * middle, a.1 + uy * middle);
    let to_edge = |circle: At, wide: f64, (dx, dy): At| {
        let (x, y) = (inside.0 - circle.0, inside.1 - circle.1);
        let along = x * dx + y * dy;
        -along + (along * along - (x * x + y * y - wide * wide)).max(0.).sqrt()
    };
    let corners = (0..CORNERS).map(|step| {
        let (sin, cos) = (step as f64 / CORNERS as f64 * TAU).sin_cos();
        let far = to_edge(a, wide_a, (cos, sin)).min(to_edge(b, wide_b, (cos, sin)));
        (inside.0 + cos * far, inside.1 + sin * far)
    });
    corners.collect()
}

pub fn ground(bounds: Bounds<Pixels>, horizon: &[At], color: Hsla, window: &mut Window) {
    let place = |(x, y): At| point(bounds.center().x + px(x as f32), bounds.top() + px(y as f32));
    let (Some(first), Some(last)) = (horizon.first(), horizon.last()) else { return };
    let under = f64::from(bounds.size.height.as_f32()) + 40.;
    let corners = horizon.iter().copied().chain([(last.0, last.1.max(under)), (first.0, first.1.max(under))]);
    filled(corners.map(place), color, window);
    for pair in horizon.windows(2) {
        line(place(pair[0]), place(pair[1]), 1., white().opacity(0.22), window);
    }
}

fn circle(at: Point<Pixels>, radius: f32, color: Hsla, window: &mut Window) {
    let origin = at - point(px(radius), px(radius));
    let bounds = Bounds { origin, size: size(px(radius * 2.), px(radius * 2.)) };
    window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
}

/// Soft light around something round.
fn glow(at: Point<Pixels>, radius: f32, far: f32, color: Hsla, window: &mut Window) {
    let origin = at - point(px(radius), px(radius));
    let bounds = Bounds { origin, size: size(px(radius * 2.), px(radius * 2.)) };
    let light = BoxShadow::new(px(0.), px(0.), color).blur_radius(px(far)).spread_radius(px(far * 0.15));
    window.paint_drop_shadows(bounds, Corners::all(px(radius)), &[light]);
}

fn line(from: Point<Pixels>, to: Point<Pixels>, thick: f32, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(thick));
    path.move_to(from);
    path.line_to(to);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn filled(corners: impl IntoIterator<Item = Point<Pixels>>, color: Hsla, window: &mut Window) {
    let corners: Vec<_> = corners.into_iter().collect();
    if corners.len() < 3 {
        return;
    }
    let mut path = PathBuilder::fill();
    path.add_polygon(&corners, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(shape: &[At]) -> f64 {
        let pairs = shape.iter().zip(shape.iter().cycle().skip(1));
        pairs.map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.
    }

    #[test]
    fn the_moon_is_as_lit_as_it_should_be() {
        for lit in [0.03, 0.25, 0.5, 0.8, 1.] {
            assert!((area(&lit_part(lit, 0.7)) / PI - lit).abs() < 0.01, "{lit}");
        }
        // The side to the right is lit when the sun is there.
        assert!(lit_part(0.2, 0.).iter().all(|(x, _)| *x > -1e-9));
    }

    #[test]
    fn circles_share_what_they_should() {
        assert!(shared((0., 0.), 1., (3., 0.), 1.).is_empty());
        assert!((area(&shared((0., 0.), 1., (0.1, 0.2), 3.)) / PI - 1.).abs() < 0.01);
        // Two circles whose middles are one radius apart share 39 percent.
        assert!((area(&shared((0., 0.), 1., (0., 1.), 1.)) / PI - 0.391).abs() < 0.01);
    }
}
