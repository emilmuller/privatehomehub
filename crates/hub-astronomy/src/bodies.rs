//! Where the sun, the moon and the planets are, after Jean Meeus' "Astronomical Algorithms" and the theory VSOP87.

use std::f64::consts::TAU;

use astro::{
    ecliptic::mn_oblq_laskar,
    planet::Planet,
    time::{delta_t, mn_sidr},
};
use jiff::Timestamp;

use crate::almanac;

const UNIX_EPOCH_JULIAN: f64 = 2_440_587.5;
const SECONDS_PER_DAY: f64 = 86_400.0;
const J2000: f64 = 2_451_545.0;
pub const KM_PER_AU: f64 = 149_597_870.7;
pub const EARTH_RADIUS: f64 = 6_378.14;
const SUN_RADIUS: f64 = 695_700.0;
const MOON_RADIUS: f64 = 1_737.4;

pub use hub_protocol::sky::SkyBody as Body;

fn planet(body: Body) -> Option<Planet> {
    Some(match body {
        Body::Sun | Body::Moon => return None,
        Body::Mercury => Planet::Mercury,
        Body::Venus => Planet::Venus,
        Body::Mars => Planet::Mars,
        Body::Jupiter => Planet::Jupiter,
        Body::Saturn => Planet::Saturn,
    })
}

/// A point in the sky that turns with the stars, in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub ascension: f64,
    pub declination: f64,
}

impl Point {
    /// From degrees.
    pub const fn new(ascension: f64, declination: f64) -> Self {
        Self { ascension: ascension.to_radians(), declination: declination.to_radians() }
    }

    fn vector(self) -> [f64; 3] {
        let (sin, cos) = self.declination.sin_cos();
        [cos * self.ascension.cos(), cos * self.ascension.sin(), sin]
    }

    fn of(v: [f64; 3]) -> (Self, f64) {
        let long = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        (Self { ascension: v[1].atan2(v[0]).rem_euclid(TAU), declination: (v[2] / long).asin() }, long)
    }

    /// Between two points as somebody sees them, in radians.
    pub fn apart(self, other: Self) -> f64 {
        let (a, b) = (self.vector(), other.vector());
        let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]].map(|x| x * x);
        let dot: f64 = a.iter().zip(b).map(|(a, b)| a * b).sum();
        cross.iter().sum::<f64>().sqrt().atan2(dot)
    }

    pub fn opposite(self) -> Self {
        Self { ascension: (self.ascension + TAU / 2.).rem_euclid(TAU), declination: -self.declination }
    }
}

/// Where a body is, and how far from who looks, in kilometers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub at: Point,
    pub distance: f64,
}

/// Where to look, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Direction {
    /// From the north over the east: 180 is the south.
    pub azimuth: f64,
    /// Over the horizon, or under it when that is negative.
    pub height: f64,
}

impl Direction {
    /// A few degrees on the way to another one.
    pub fn towards(self, other: Self, degrees: f64) -> Self {
        let vector =
            |at: Self| Point { ascension: at.azimuth.to_radians(), declination: at.height.to_radians() }.vector();
        let (a, b) = (vector(self), vector(other));
        let dot: f64 = a.iter().zip(b).map(|(a, b)| a * b).sum();
        let away: [f64; 3] = std::array::from_fn(|i| b[i] - dot * a[i]);
        let long = away.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (at, _) = Point::of(std::array::from_fn(|i| a[i] * cos + away[i] / long * sin));
        Self { azimuth: at.ascension.to_degrees(), height: at.declination.to_degrees() }
    }
}

/// A moment with everything that is the same for all bodies.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    /// By the clocks that ignore the slowing of the earth.
    julian: f64,
    tilt: f64,
    nutation: f64,
    /// How far the earth has turned in Greenwich.
    turned: f64,
}

impl Moment {
    pub fn new(at: Timestamp) -> Self {
        let universal = at.as_millisecond() as f64 / 1000. / SECONDS_PER_DAY + UNIX_EPOCH_JULIAN;
        let date = jiff::tz::TimeZone::UTC.to_datetime(at).date();
        let julian = universal + delta_t(date.year().into(), date.month() as u8) / SECONDS_PER_DAY;
        let (nutation, in_tilt) = almanac::nods(julian);
        let tilt = mn_oblq_laskar(julian) + in_tilt;
        Self { julian, tilt, nutation, turned: mn_sidr(universal) + nutation * tilt.cos() }
    }

    fn from_ecliptic(&self, longitude: f64, latitude: f64) -> Point {
        let (sin, cos) = self.tilt.sin_cos();
        let v = Point { ascension: longitude, declination: latitude }.vector();
        Point::of([v[0], v[1] * cos - v[2] * sin, v[1] * sin + v[2] * cos]).0
    }

    /// As seen from the middle of the earth.
    pub fn position(&self, body: Body) -> Position {
        let (longitude, latitude, distance) = self.on_ecliptic(body);
        Position { at: self.from_ecliptic(longitude, latitude), distance }
    }

    /// Longitude and latitude on the path of the sun, in radians, and the distance in kilometers.
    pub fn on_ecliptic(&self, body: Body) -> (f64, f64, f64) {
        let (longitude, latitude, distance) = match planet(body) {
            Some(planet) => {
                let (longitude, latitude, distance) = almanac::from_the_earth(&planet, self.julian);
                (longitude, latitude, distance * KM_PER_AU)
            }
            None if body == Body::Moon => {
                let (at, distance) = astro::lunar::geocent_ecl_pos(self.julian);
                (at.long, at.lat, distance)
            }
            None => {
                let (longitude, latitude, distance) = almanac::sun(self.julian);
                // Light needs eight minutes to get here, in which the earth moves on.
                (longitude - (20.4898 / 3600.0 / distance).to_radians(), latitude, distance * KM_PER_AU)
            }
        };
        ((longitude + self.nutation).rem_euclid(TAU), latitude, distance)
    }

    /// How far the sun has come on its way through the year, as lists of meteor showers count it, in degrees.
    pub fn solar_longitude(&self) -> f64 {
        // Those lists use the axes of the year 2000.
        let since = (self.julian - J2000) / 36_525.;
        (self.on_ecliptic(Body::Sun).0.to_degrees() - 1.396_971 * since).rem_euclid(360.)
    }

    /// Moves a point of the year 2000, such as a star, to where the axis of the earth has it now.
    pub fn precessed(&self, point: Point) -> Point {
        let t = (self.julian - J2000) / 36_525.;
        let seconds = |x: f64| (x / 3600.).to_radians();
        let zeta = seconds(2306.2181 * t + 0.30188 * t * t);
        let z = seconds(2306.2181 * t + 1.09468 * t * t);
        let theta = seconds(2004.3109 * t - 0.42665 * t * t);
        let (sin, cos) = point.declination.sin_cos();
        let turned = point.ascension + zeta;
        let a = cos * turned.sin();
        let b = theta.cos() * cos * turned.cos() - theta.sin() * sin;
        let c = theta.sin() * cos * turned.cos() + theta.cos() * sin;
        Point { ascension: (a.atan2(b) + z).rem_euclid(TAU), declination: c.clamp(-1., 1.).asin() }
    }
}

/// Somewhere on Earth, at some moment.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub moment: Moment,
    latitude: f64,
    /// How far the sky has turned here.
    turned: f64,
}

impl View {
    /// The place is in degrees north and east.
    pub fn new(at: Timestamp, latitude: f64, longitude: f64) -> Self {
        let moment = Moment::new(at);
        let latitude = latitude.clamp(-89.99, 89.99).to_radians();
        Self { moment, latitude, turned: moment.turned + longitude.to_radians() }
    }

    /// The moon is so near that people in different places see it in front of different stars.
    pub fn position(&self, body: Body) -> Position {
        self.from_here(self.moment.position(body))
    }

    pub fn from_here(&self, position: Position) -> Position {
        // The earth is a little flat.
        let u = (0.996_647_19 * self.latitude.tan()).atan();
        let (up, out) = (0.996_647_19 * u.sin() * EARTH_RADIUS, u.cos() * EARTH_RADIUS);
        let here = [out * self.turned.cos(), out * self.turned.sin(), up];
        let there = position.at.vector();
        let seen = std::array::from_fn(|i| there[i] * position.distance - here[i]);
        let (at, distance) = Point::of(seen);
        Position { at, distance }
    }

    pub fn direction(&self, point: Point) -> Direction {
        let turn = self.turned - point.ascension;
        let (sin, cos) = point.declination.sin_cos();
        let (north, up) = self.latitude.sin_cos();
        let height = (north * sin + up * cos * turn.cos()).clamp(-1., 1.).asin();
        let azimuth = (-cos * turn.sin()).atan2(sin * up - cos * north * turn.cos());
        Direction { azimuth: azimuth.to_degrees().rem_euclid(360.), height: height.to_degrees() }
    }

    pub fn look_at(&self, body: Body) -> Direction {
        self.direction(self.position(body).at)
    }

    /// How far the sun stands over the horizon, in degrees.
    pub fn sun(&self) -> f64 {
        self.look_at(Body::Sun).height
    }
}

/// Half of how wide the sun or the moon looks from a distance, in radians.
pub fn half_width(body: Body, distance: f64) -> f64 {
    let radius = if body == Body::Sun { SUN_RADIUS } else { MOON_RADIUS };
    (radius / distance).asin()
}

/// How much of the moon is lit, from 0 to 1.
pub fn moon_light(moment: &Moment) -> f64 {
    (1. - moment.position(Body::Moon).at.apart(moment.position(Body::Sun).at).cos()) / 2.
}
