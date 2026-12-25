//! Which part of the map is in view, and how it gets from one to another.

use std::time::{Duration, Instant};

use hub_map::{Frame, Spot, World};

pub const FARTHEST: f64 = 1.2;
pub const CLOSEST: f64 = 19.;
/// How far from the edges of the map everybody is who should be in view.
const MARGIN: f32 = 65.;
/// How much of the top a line of words takes that lies on a small map.
pub const LABEL: f32 = 22.;
/// How long it takes to go somewhere else.
const FLIGHT: Duration = Duration::from_millis(520);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub center: World,
    pub zoom: f64,
}

impl Look {
    /// The same for this window, whose size is in pixels of the layout.
    pub fn frame(self, (width, height): (f32, f32), scale: f32) -> Frame {
        Frame { center: self.center, zoom: self.zoom, width, height, scale }
    }

    /// Where the pictures of the map are exactly as many pixels wide as they take on the screen, so that they are sharp.
    pub fn sharp(self, scale: f32) -> Self {
        let zoom = self.zoom.clamp(FARTHEST, CLOSEST);
        let wide = 512. * f64::from(scale);
        let pixels = (wide * (zoom - zoom.floor()).exp2()).round();
        Self { zoom: zoom.floor() + (pixels / wide).log2(), ..self }
    }

    /// Sees all of these, with room around them. `closest` is as near as it goes for a single one.
    pub fn around(spots: &[Spot], (width, height): (f32, f32), closest: f64) -> Option<Self> {
        let first = spots.first()?.on_map();
        let (mut low, mut high) = (first, first);
        for spot in spots.iter().map(|spot| spot.on_map()) {
            low = World { x: low.x.min(spot.x), y: low.y.min(spot.y) };
            high = World { x: high.x.max(spot.x), y: high.y.max(spot.y) };
        }
        // For the faces, and for what lies on the edges of the map.
        let room = |length: f32| f64::from((length - 2. * MARGIN).max(length * 0.38));
        let fits = |length: f64, room: f64| if length > 0. { (room / length / 512.).log2() } else { CLOSEST };
        let zoom = fits(high.x - low.x, room(width)).min(fits(high.y - low.y, room(height)));
        let center = World { x: (low.x + high.x) / 2., y: (low.y + high.y) / 2. };
        Some(Self { center, zoom: zoom.clamp(FARTHEST, closest) })
    }

    /// Whether all of these are far enough from the edges. A little less than [`Look::around`] leaves, so that it is
    /// content with that. `covered` is how much on the left and at the top something else lies on.
    pub fn sees(&self, spots: &[Spot], size: (f32, f32), covered: (f32, f32)) -> bool {
        let frame = self.frame(size, 1.);
        let edge = |length: f32| (length * 0.16).min(MARGIN * 0.7);
        let (side, top) = (edge(size.0 - covered.0), edge(size.1));
        spots.iter().all(|spot| {
            let (x, y) = frame.place(spot.on_map());
            (covered.0 + side..size.0 - side).contains(&x) && (covered.1 + top..size.1 - top).contains(&y)
        })
    }

    /// Closer or further away, while what is at this point of the window stays there.
    pub fn zoomed(self, by: f64, (x, y): (f32, f32), size: (f32, f32)) -> Self {
        let before = self.frame(size, 1.).spot(x, y);
        let zoom = (self.zoom + by).clamp(FARTHEST, CLOSEST);
        let after = Self { zoom, ..self }.frame(size, 1.).spot(x, y);
        let center = World { x: self.center.x + before.x - after.x, y: self.center.y + before.y - after.y };
        Self { center, zoom }.on_earth()
    }

    pub fn moved(self, (x, y): (f32, f32)) -> Self {
        let world = 512. * self.zoom.exp2();
        let center = World { x: self.center.x - f64::from(x) / world, y: self.center.y - f64::from(y) / world };
        Self { center, ..self }.on_earth()
    }

    fn on_earth(self) -> Self {
        Self { center: World { x: self.center.x.clamp(0., 1.), y: self.center.y.clamp(0., 1.) }, ..self }
    }
}

/// On the way from one look to another.
#[derive(Debug, Clone, Copy)]
pub struct Flight {
    from: Look,
    pub to: Look,
    since: Instant,
    time: Duration,
}

impl Flight {
    pub fn new(from: Look, to: Look) -> Self {
        Self { from, to, since: Instant::now(), time: FLIGHT }
    }

    /// For the wheel, which has to answer at once.
    pub fn quick(from: Look, to: Look) -> Self {
        Self { time: Duration::from_millis(210), ..Self::new(from, to) }
    }

    pub fn is_over(&self) -> bool {
        self.since.elapsed() >= self.time
    }

    pub fn now(&self) -> Look {
        let t = (self.since.elapsed().as_secs_f64() / self.time.as_secs_f64()).min(1.);
        let t = 1. - (1. - t).powi(3);
        let zoom = self.from.zoom + (self.to.zoom - self.from.zoom) * t;
        // The middle moves with how much of the map is in view, so that whatever both looks have in common goes
        // straight to its new place.
        let (a, b) = ((-self.from.zoom).exp2(), (-self.to.zoom).exp2());
        let part = if (a - b).abs() < a * 1e-6 { t } else { (a - (-zoom).exp2()) / (a - b) };
        let between = |from: f64, to: f64| from + (to - from) * part;
        let center = World {
            x: between(self.from.center.x, self.to.center.x),
            y: between(self.from.center.y, self.to.center.y),
        };
        Look { center, zoom }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (800., 600.);
    const OSLO: Spot = Spot { latitude: 59.9139, longitude: 10.7522 };

    fn is_near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6
    }

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let look = Look { center: OSLO.on_map(), zoom: 13. };
        let point = (120., 480.);
        let spot = look.frame(SIZE, 1.).spot(point.0, point.1);
        let closer = look.zoomed(1.7, point, SIZE);
        assert!(is_near(closer.frame(SIZE, 1.).place(spot), point));
        // Also on the way there.
        let halfway = Flight { since: Instant::now() - FLIGHT / 3, ..Flight::new(look, closer) }.now();
        assert!(halfway.zoom > 13. && halfway.zoom < closer.zoom);
        assert!(is_near(halfway.frame(SIZE, 1.).place(spot), point));
    }

    #[test]
    fn everybody_is_in_view() {
        let bergen = Spot { latitude: 60.3913, longitude: 5.3221 };
        let look = Look::around(&[OSLO, bergen], SIZE, 15.).unwrap();
        for spot in [OSLO, bergen] {
            let (x, y) = look.frame(SIZE, 1.).place(spot.on_map());
            assert!((50.0..750.).contains(&x) && (50.0..550.).contains(&y));
        }
        // Otherwise the map would go on looking for a better place forever.
        for size in [SIZE, (300., 170.), (180., 900.), (1080., 700.)] {
            let look = Look::around(&[OSLO, bergen], size, 15.).unwrap().sharp(1.25);
            assert!(look.sees(&[OSLO, bergen], size, (0., 0.)), "{size:?}");
        }
        // Something may lie on the top of a small one.
        for size in [(312., 176.), (300., 170.)] {
            let look = Look::around(&[OSLO, bergen], size, 15.).unwrap().sharp(1.25);
            assert!(look.sees(&[OSLO, bergen], size, (0., LABEL)), "{size:?}");
        }
        assert_eq!(Look::around(&[OSLO], SIZE, 15.).unwrap().zoom, 15.);
        assert!(Look::around(&[], SIZE, 15.).is_none());
    }

    #[test]
    fn pictures_fit_the_pixels() {
        for scale in [1., 1.25, 1.5, 2.] {
            let look = Look { center: OSLO.on_map(), zoom: 13.37 }.sharp(scale);
            let wide = 512. * (look.zoom - 13.).exp2() * f64::from(scale);
            assert!((wide - wide.round()).abs() < 1e-6 && (look.zoom - 13.37).abs() < 0.01);
        }
    }
}
