//! When to go outside for the northern lights, or for the southern ones.

use hub_protocol::weather::Forecast;
use jiff::{SignedDuration, Timestamp};

use crate::sun_height;

/// The sun has to be this far under the horizon, in degrees, or the sky is too bright.
const DARK: f64 = -8.0;
/// Weaker ones only show on photos.
const WEAK: f64 = 0.3;
/// How much of the sky can be covered so that there is still something to see.
const COVERED: f64 = 0.7;
const STEP: SignedDuration = SignedDuration::from_mins(30);

/// The lights in the coming night, as somebody sees them who goes outside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightLights {
    pub from: Timestamp,
    pub until: Timestamp,
    /// The strongest, from 0 to 1.
    pub strength: f64,
}

/// Whether it is dark enough for them.
pub fn is_dark(moment: Timestamp, latitude: f64, longitude: f64) -> bool {
    sun_height(moment, latitude, longitude) < DARK
}

/// The next time within a day when it is dark, the sky is clear enough and the lights are strong enough to be seen at a
/// place.
pub fn night_lights(forecast: &Forecast, latitude: f64, longitude: f64, now: Timestamp) -> Option<NightLights> {
    let strength = |moment: Timestamp| {
        let lights = forecast.more.lights_at(moment)?;
        let is_clear = forecast.at(moment).is_some_and(|hour| hour.clouds < COVERED && !hour.sky.is_wet());
        (is_clear && lights.strength >= WEAK && is_dark(moment, latitude, longitude)).then_some(lights.strength)
    };
    // Now, and then every full and every half hour.
    let half = now.as_second().div_euclid(STEP.as_secs()) * STEP.as_secs();
    let half = Timestamp::from_second(half).ok()?;
    let moments = (0..48).map(|step| (half + STEP * step).max(now));
    let seen = moments.map(|moment| (moment, strength(moment))).skip_while(|(_, strength)| strength.is_none());
    let mut lights: Option<NightLights> = None;
    for (from, strength) in seen.map_while(|(moment, strength)| Some((moment, strength?))) {
        let until = if from == now { half + STEP } else { from + STEP };
        let lights = lights.get_or_insert(NightLights { from, until, strength });
        (lights.until, lights.strength) = (until, lights.strength.max(strength));
    }
    lights
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::{Lights, Sky, WeatherHour};

    use super::*;

    #[test]
    fn they_need_a_dark_and_clear_sky() {
        let start: Timestamp = "2026-12-25T12:00:00Z".parse().unwrap();
        let hour = |ahead: i64| {
            let from = start + SignedDuration::from_hours(ahead);
            // Clouds until ten in the evening.
            WeatherHour { clouds: if ahead < 9 { 1.0 } else { 0.2 }, ..WeatherHour::new(from, 1, Sky::Clear, -5.0) }
        };
        let mut forecast = Forecast::new("Europe/Oslo", start, (0..30).map(hour).collect(), vec![]);
        assert_eq!(night_lights(&forecast, 69.65, 18.96, start), None);
        let lights = |(step, strength): (i32, f64)| Lights {
            from: start + Lights::LONG * step,
            kp: 5.0,
            strength,
            south: false,
        };
        forecast.more.lights =
            [0.8, 0.8, 0.8, 0.5, 0.6, 0.1].into_iter().zip(0..).map(|(a, b)| lights((b, a))).collect();
        let seen = night_lights(&forecast, 69.65, 18.96, start).unwrap();
        let hours = |moment: Timestamp| moment.duration_since(start).as_hours();
        assert_eq!((hours(seen.from), hours(seen.until), seen.strength), (9, 15, 0.6));
        // In June it never gets dark there.
        let summer = SignedDuration::from_hours(24 * 180);
        assert!(!is_dark(start + summer, 69.65, 18.96));
    }
}
