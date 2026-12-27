//! Which part of the map is in view, and how it gets from one to another.

use std::time::Duration;

use hub_map::{Frame, Spot, World};
use hub_tasks::Instant;

pub const FARTHEST: f64 = 1.2;
pub const CLOSEST: f64 = 19.;
/// How far from the edges of the map everybody is who should be in view.
const MARGIN: f32 = 65.;
/// How much of the top a line of words takes that lies on a small map.
pub const LABEL: f32 = 22.;
/// How long the wheel takes, which has to answer at once.
const QUICK: Duration = Duration::from_millis(210);
/// How much of the way between two places goes into rising above them. People find this much the most natural, see
/// "Smooth and efficient zooming and panning" by Van Wijk and Nuij.
const RISE: f64 = 1.42;
/// A journey waits no longer than this for the pictures of what it passes.
const PATIENCE: Duration = Duration::from_millis(120);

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
    pub fn zoomed(self, by: f64, (x, y): (f32, f32), size: (f32, f32), scale: f32) -> Self {
        let before = self.frame(size, 1.).spot(x, y);
        let least = Self::farthest(size, scale);
        let zoom = (self.zoom + by).clamp(least, CLOSEST);
        let after = Self { zoom, ..self }.frame(size, 1.).spot(x, y);
        let center = World { x: self.center.x + before.x - after.x, y: self.center.y + before.y - after.y };
        Self { center, zoom }.filling(size, scale)
    }

    pub fn moved(self, (x, y): (f32, f32)) -> Self {
        let world = 512. * self.zoom.exp2();
        let center = World { x: self.center.x - f64::from(x) / world, y: self.center.y - f64::from(y) / world };
        Self { center, ..self }
    }

    /// As far away as it goes in a window of this size: the whole of it shows the world, and pictures are sharp.
    fn farthest((width, height): (f32, f32), scale: f32) -> f64 {
        let least = f64::from(width.max(height) / 512.).log2().max(FARTHEST);
        let wide = 512. * f64::from(scale);
        least.floor() + ((wide * (least - least.floor()).exp2()).ceil() / wide).log2()
    }

    /// The nearest look that has nothing but the world in view. Beyond its edges there is nothing to see.
    pub fn filling(self, size: (f32, f32), scale: f32) -> Self {
        let zoom = self.zoom.max(Self::farthest(size, scale));
        let world = 512. * zoom.exp2();
        let within = |at: f64, length: f32| {
            let half = (f64::from(length) / 2. / world).min(0.5);
            at.clamp(half, 1. - half)
        };
        Self { center: World { x: within(self.center.x, size.0), y: within(self.center.y, size.1) }, zoom }
    }

    /// Whether nobody could tell the two apart.
    pub fn is_like(&self, other: &Self) -> bool {
        let pixels = 512. * self.zoom.exp2();
        let apart = (self.center.x - other.center.x).hypot(self.center.y - other.center.y) * pixels;
        apart < 1. && (self.zoom - other.zoom).abs() < 0.01
    }
}

/// On the way from one look to another.
#[derive(Debug, Clone, Copy)]
pub struct Flight {
    from: Look,
    pub to: Look,
    way: Way,
    /// When it was asked for, and when it set off.
    asked: Instant,
    since: Option<Instant>,
    time: Duration,
    /// It was moving already when it was sent here.
    is_rolling: bool,
}

#[derive(Debug, Clone, Copy)]
enum Way {
    /// Whatever both looks have in common goes straight to its new place.
    Straight,
    /// Rises until both places are nearly in view, and comes down at the other one, so that the ground always passes at
    /// a speed that eyes can follow. `start` and `length` are along a curve.
    Over { start: f64, length: f64, wide: f64, apart: f64 },
}

impl Flight {
    /// A journey to another place. `is_rolling` if the map moves already.
    pub fn new(from: Look, to: Look, size: (f32, f32), is_rolling: bool) -> Self {
        // All in widths of the world.
        let window = f64::from(size.0.max(size.1)) / 512.;
        let (wide, goal) = (window * (-from.zoom).exp2(), window * (-to.zoom).exp2());
        let apart = (from.center.x - to.center.x).hypot(from.center.y - to.center.y);
        let way = if apart < goal.min(wide) * 1e-3 {
            Way::Straight
        } else {
            let bend = RISE.powi(4) * apart * apart;
            let angle = |wide: f64, bend: f64, other: f64| {
                -((goal * goal - other + bend) / (2. * wide * RISE * RISE * apart)).asinh()
            };
            let (start, end) = (angle(wide, bend, wide * wide), angle(goal, -bend, wide * wide));
            Way::Over { start, length: (end - start) / RISE, wide, apart }
        };
        let length = match way {
            Way::Straight => (from.zoom - to.zoom).abs() * std::f64::consts::LN_2 / RISE,
            Way::Over { length, .. } => length,
        };
        let time = Duration::from_millis((280. + 150. * length).min(1150.) as u64);
        let now = Instant::now();
        Self { from, to, way, asked: now, since: is_rolling.then_some(now), time, is_rolling }
    }

    /// For the wheel.
    pub fn quick(from: Look, to: Look) -> Self {
        let now = Instant::now();
        Self { from, to, way: Way::Straight, asked: now, since: Some(now), time: QUICK, is_rolling: true }
    }

    /// Whether it leaves what is in view now.
    pub fn is_journey(&self) -> bool {
        matches!(self.way, Way::Over { .. })
    }

    /// Sets off as soon as the pictures for the way are there, or after a moment. Returns whether it did so now.
    pub fn set_off(&mut self, is_ready: bool) -> bool {
        let sets_off = self.since.is_none() && (is_ready || self.asked.elapsed() >= PATIENCE);
        if sets_off {
            self.since = Some(Instant::now());
        }
        sets_off
    }

    pub fn is_over(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() >= self.time)
    }

    /// How much of the time has passed, from 0 to 1.
    pub fn passed(&self) -> f64 {
        self.since.map_or(0., |since| (since.elapsed().as_secs_f64() / self.time.as_secs_f64()).min(1.))
    }

    pub fn now(&self) -> Look {
        let t = self.passed();
        // What stands still starts gently. What moves already goes on.
        let t = if self.is_rolling { t } else { t.powf(1.6) };
        self.at(1. - (1. - t).powi(3))
    }

    /// Some looks on the way, for the pictures that it needs.
    pub fn stops(&self) -> impl Iterator<Item = Look> + use<> {
        let (flight, count) = (*self, if self.is_journey() { 7 } else { 0 });
        (0..count).map(move |stop| flight.at((f64::from(stop) + 0.5) / f64::from(count)))
    }

    /// The look after this much of the way.
    fn at(&self, part: f64) -> Look {
        if part >= 1. {
            return self.to;
        }
        let (zoom, part) = match self.way {
            Way::Straight => {
                let zoom = self.from.zoom + (self.to.zoom - self.from.zoom) * part;
                // The middle moves with how much of the map is in view.
                let (a, b) = ((-self.from.zoom).exp2(), (-self.to.zoom).exp2());
                (zoom, if (a - b).abs() < a * 1e-6 { part } else { (a - (-zoom).exp2()) / (a - b) })
            }
            Way::Over { start, length, wide, apart } => {
                let here = start + RISE * length * part;
                let gone = wide / (RISE * RISE) * (start.cosh() * here.tanh() - start.sinh());
                (self.from.zoom - (start.cosh() / here.cosh()).log2(), (gone / apart).clamp(0., 1.))
            }
        };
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
        let closer = look.zoomed(1.7, point, SIZE, 1.);
        assert!(is_near(closer.frame(SIZE, 1.).place(spot), point));
        // Also on the way there.
        let halfway = Flight::quick(look, closer).at(0.6);
        assert!(halfway.zoom > 13. && halfway.zoom < closer.zoom);
        assert!(is_near(halfway.frame(SIZE, 1.).place(spot), point));
    }

    #[test]
    fn a_journey_rises_and_comes_down() {
        let at = |latitude, longitude, zoom| Look { center: Spot { latitude, longitude }.on_map(), zoom };
        let here = at(59.9139, 10.7522, 16.6);
        // The next street, the other side of town, another country with another zoom, and the other side of the world.
        let there = [(59.9145, 10.7535, 16.6), (59.95, 10.69, 16.6), (48.85, 2.35, 12.), (-36.85, 174.76, 16.6)];
        let mut before = 17.;
        for (latitude, longitude, zoom) in there {
            let to = at(latitude, longitude, zoom);
            let flight = Flight::new(here, to, SIZE, false);
            assert!(flight.is_journey() && flight.at(0.).is_like(&here) && flight.at(0.999_999).is_like(&to));
            let lowest = (0..100).map(|step| flight.at(f64::from(step) / 100.).zoom).fold(20., f64::min);
            assert!(lowest < before, "it rises higher, the further it goes");
            before = lowest;
            // No step is larger than what eyes can follow.
            for step in 0..60 {
                let (a, b) = (flight.at(f64::from(step) / 60.), flight.at(f64::from(step + 1) / 60.));
                let (x, y) = a.frame(SIZE, 1.).place(b.center);
                assert!((x - 400.).hypot(y - 300.) < 260., "{step} {x} {y}");
            }
        }
    }

    #[test]
    fn there_is_nothing_beside_the_world() {
        for size in [SIZE, (1140., 1140.), (3440., 700.), (312., 176.), (400., 1800.)] {
            for scale in [1., 1.25, 1.5] {
                for (x, y, zoom) in [(0., 0., 1.), (1., 1., 3.), (0.5, 0.1, 0.), (0.2, 0.99, 5.3)] {
                    let look = Look { center: World { x, y }, zoom }.sharp(scale).filling(size, scale);
                    let frame = look.frame(size, 1.);
                    let (low, high) = (frame.place(World { x: 0., y: 0. }), frame.place(World { x: 1., y: 1. }));
                    assert!(low.0 < 0.01 && low.1 < 0.01 && high.0 > size.0 - 0.01 && high.1 > size.1 - 0.01);
                    assert!(look.is_like(&look.sharp(scale).filling(size, scale)), "it stays as it is");
                }
            }
        }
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
