//! Where the planets are, looked up instead of worked out. The theory VSOP87 adds up thousands of waves for each of them,
//! and a search for what there is to see in a month needs them thousands of times: on a small computer, that takes seconds.
//! But a planet moves so evenly that a few positions in each of its years are enough to know all others. Those are worked
//! out once, and the rest is a smooth line through the four that are nearest.

use std::{
    collections::HashMap,
    f64::consts::{PI, TAU},
    sync::{LazyLock, RwLock},
};

use astro::{
    nutation::nutation,
    planet::{Planet, geocent_geomet_ecl_coords, heliocent_coords},
};

/// What is known about a day: for a planet, its longitude and latitude as seen from the sun, in radians, and how far from it
/// that is.
type Known = [f64; 3];

/// Enough for a few hundred years of Mars, or ten of everything. It takes less than a megabyte.
const MOST: usize = 10_000;

static KNOWN: LazyLock<RwLock<HashMap<(u8, i32), Known>>> = LazyLock::new(RwLock::default);

/// The days between two positions that are worked out. Each line is at most half an arcsecond off, which is a thousandth of
/// how wide the moon looks.
fn step(planet: &Planet) -> (u8, f64) {
    match planet {
        Planet::Mercury => (1, 1.),
        Planet::Venus => (2, 4.),
        // The moon pulls it to and fro every month.
        Planet::Earth => (3, 2.),
        Planet::Mars => (4, 8.),
        Planet::Jupiter => (5, 16.),
        Planet::Saturn => (6, 16.),
        Planet::Uranus => (7, 32.),
        Planet::Neptune => (8, 32.),
    }
}

/// The value at a day, from a smooth line through the two days before and the two after it. `TURNS` are those that begin
/// again after a full turn.
fn between<const TURNS: usize>(of: u8, step: f64, julian: f64, work_out: impl Fn(f64) -> Known) -> Known {
    let at = julian / step;
    let before = at.floor();
    let t = at - before;
    let days = [-1, 0, 1, 2].map(|day| before as i32 + day);
    let look_up = |days: [i32; 4]| {
        let known = KNOWN.read().unwrap_or_else(|broken| broken.into_inner());
        days.map(|day| known.get(&(of, day)).copied())
    };
    let values: [Known; 4] = {
        let found = look_up(days);
        std::array::from_fn(|index| {
            found[index].unwrap_or_else(|| {
                let new = work_out(f64::from(days[index]) * step);
                let mut known = KNOWN.write().unwrap_or_else(|broken| broken.into_inner());
                if known.len() >= MOST {
                    known.clear();
                }
                known.insert((of, days[index]), new);
                new
            })
        })
    };
    // After Lagrange.
    let weights = [
        -t * (t - 1.) * (t - 2.) / 6.,
        (t + 1.) * (t - 1.) * (t - 2.) / 2.,
        -(t + 1.) * t * (t - 2.) / 2.,
        (t + 1.) * t * (t - 1.) / 6.,
    ];
    std::array::from_fn(|part| {
        let first = values[1][part];
        let away = |value: &Known| match part < TURNS {
            true => (value[part] - first + PI).rem_euclid(TAU) - PI,
            false => value[part] - first,
        };
        first + values.iter().zip(weights).map(|(value, weight)| away(value) * weight).sum::<f64>()
    })
}

/// As seen from the sun: longitude and latitude in radians, and the distance in astronomical units.
fn from_the_sun(planet: &Planet, julian: f64) -> (f64, f64, f64) {
    let (of, step) = step(planet);
    let [longitude, latitude, distance] = between::<2>(of, step, julian, |day| heliocent_coords(planet, day).into());
    (longitude, latitude, distance)
}

/// As seen from the earth, where the light shows it: longitude and latitude in radians, and the distance in astronomical
/// units.
pub fn from_the_earth(planet: &Planet, julian: f64) -> (f64, f64, f64) {
    let here = from_the_sun(&Planet::Earth, julian);
    let there = |julian: f64| {
        let there = from_the_sun(planet, julian);
        geocent_geomet_ecl_coords(here.0, here.1, here.2, there.0, there.1, there.2)
    };
    // Its light was on the way for so many days.
    let light = there(julian).3;
    let (longitude, latitude, distance, _) = there(julian - light);
    (longitude, latitude, distance)
}

/// The sun as seen from the earth.
pub fn sun(julian: f64) -> (f64, f64, f64) {
    let (longitude, latitude, distance) = from_the_sun(&Planet::Earth, julian);
    (longitude + PI, -latitude, distance)
}

/// How far the axis of the earth nods: along the path of the sun, and in its tilt.
pub fn nods(julian: f64) -> (f64, f64) {
    let [along, tilt, _] = between::<0>(0, 1., julian, |day| {
        let (along, tilt) = nutation(day);
        [along, tilt, 0.]
    });
    (along, tilt)
}

#[cfg(test)]
mod tests {
    use astro::planet::geocent_apprnt_ecl_coords;

    use super::*;

    fn apart(a: f64, b: f64) -> f64 {
        ((a - b + PI).rem_euclid(TAU) - PI).abs().to_degrees() * 3600.
    }

    #[test]
    fn the_line_is_as_good_as_the_theory() {
        // Some days over 60 years, at all times of the day.
        for day in (0..60).map(|year| 2_451_545. + f64::from(year) * 371.37) {
            for (planet, most) in [
                (Planet::Mercury, 1.),
                (Planet::Venus, 1.),
                (Planet::Mars, 1.),
                (Planet::Jupiter, 1.),
                (Planet::Saturn, 1.),
            ] {
                let (at, distance) = geocent_apprnt_ecl_coords(&planet, day);
                let found = from_the_earth(&planet, day);
                let off = apart(found.0, at.long).max(apart(found.1, at.lat));
                assert!(off < most, "{off} arcseconds on {day}");
                assert!((found.2 / distance - 1.).abs() < 1e-5);
            }
            let (at, distance) = astro::sun::geocent_ecl_pos(day);
            let found = sun(day);
            assert!(apart(found.0, at.long) < 0.05 && apart(found.1, at.lat) < 0.05);
            assert!((found.2 / distance - 1.).abs() < 1e-6);
            let (a, b) = (nods(day), nutation(day));
            assert!(apart(a.0, b.0) < 0.01 && apart(a.1, b.1) < 0.01);
        }
    }
}
