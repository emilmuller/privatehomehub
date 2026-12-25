//! Brings the hours of a forecast in line with what the radar sees.
//!
//! The two come from different services, and the radar is right about the next hour and a half. Corrected here, the
//! symbols say the same as the rain to the minute, on Home, in Weather and to the assistant.

use hub_protocol::weather::{Conditions, Sky, Soon, Strength, WeatherHour};
use jiff::SignedDuration;

/// Changes the hours that the radar sees anything of.
pub fn correct(hours: &mut [WeatherHour], soon: &Soon) {
    for hour in hours.iter_mut().filter(|hour| hour.until() > soon.from && hour.from < soon.until()) {
        let until = hour.until();
        let rates: Vec<f64> = soon
            .steps()
            .filter(|(from, _)| *from + Soon::STEP > hour.from && *from < until)
            .map(|(_, rate)| rate)
            .collect();
        let sees_the_end = soon.until() >= until;
        let is_wet = rates.iter().any(|rate| *rate >= Soon::WET);
        if !sees_the_end && !is_wet {
            continue;
        }
        // Of an hour that has begun, only the rest matters.
        let left = until.duration_since(hour.from.max(soon.from)).as_secs_f64();
        let seen = (Soon::STEP * rates.len() as i32).as_secs_f64().min(left) / left;
        let rate = rates.iter().sum::<f64>() / rates.len() as f64;
        let long = SignedDuration::from_hours(hour.hours.into()).as_secs_f64() / 3600.;
        hour.precipitation = rate * long * seen + hour.precipitation * (1. - seen);
        if sees_the_end {
            hour.chance = None;
        }
        hour.sky = if is_wet { falling(hour, hour.precipitation / long) } else { dry(hour.sky) };
    }
}

fn falling(hour: &WeatherHour, rate: f64) -> Conditions {
    // Yr draws the lines here, in millimetres per hour.
    let strength = match rate {
        ..0.5 => Strength::Light,
        0.5..1. => Strength::Normal,
        _ => Strength::Heavy,
    };
    let (kind, showers) = match hour.sky.kind {
        kind if hour.sky.is_wet() => (kind, hour.sky.showers),
        before => {
            let kind = match hour.temperature {
                ..0.5 => Sky::Snow,
                0.5..1.5 => Sky::Sleet,
                _ => Sky::Rain,
            };
            (kind, matches!(before, Sky::Clear | Sky::Fair | Sky::PartlyCloudy))
        }
    };
    Conditions { kind, strength, showers, ..hour.sky }
}

fn dry(sky: Conditions) -> Conditions {
    match (sky.is_wet(), sky.showers) {
        (false, _) => sky,
        (true, true) => Sky::PartlyCloudy.into(),
        (true, false) => Sky::Cloudy.into(),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::Forecast;
    use jiff::Timestamp;

    use super::*;

    #[test]
    fn the_symbols_say_what_the_radar_sees() {
        let noon: Timestamp = "2026-12-25T12:00:00Z".parse().unwrap();
        let hour = |ahead, sky: Sky| WeatherHour {
            chance: Some(30.),
            precipitation: if Conditions::from(sky).is_wet() { 1. } else { 0. },
            ..WeatherHour::new(noon + SignedDuration::from_hours(ahead), 1, sky, 4.)
        };
        let from = noon + SignedDuration::from_mins(30);
        let corrected = |skies: [Sky; 3], rates: &[f64]| {
            let mut hours: Vec<_> = (0..).zip(skies).map(|(ahead, sky)| hour(ahead, sky)).collect();
            correct(&mut hours, &Soon { from, rates: rates.to_vec() });
            Forecast::new("UTC", noon, hours, vec![])
        };
        let said = |forecast: &Forecast| forecast.hours.iter().map(|hour| hour.sky.words()).collect::<Vec<_>>();

        // It sees half of the first hour and all of the second.
        let mut rates = vec![0.; 18];
        rates[3] = 1.2;
        let shower = corrected([Sky::PartlyCloudy, Sky::Rain, Sky::Rain], &rates);
        assert_eq!(said(&shower), ["Light rain showers", "Cloudy", "Rain"]);
        assert!((shower.hours[0].precipitation - 0.2).abs() < 1e-9);
        assert_eq!((shower.hours[1].precipitation, shower.hours[1].chance), (0., None));
        assert_eq!((shower.hours[2].precipitation, shower.hours[2].chance), (1., Some(30.)));

        // What it does not see to the end can still come.
        let some = corrected([Sky::Cloudy, Sky::Rain, Sky::Rain], &[0.; 9]);
        assert_eq!(said(&some), ["Cloudy", "Rain", "Rain"]);
        let falls = corrected([Sky::Rain, Sky::Cloudy, Sky::Cloudy], &[6.; 9]);
        assert_eq!(said(&falls), ["Heavy rain", "Heavy rain", "Cloudy"]);
        assert!((falls.hours[1].precipitation - 1.5).abs() < 1e-9);
    }
}
