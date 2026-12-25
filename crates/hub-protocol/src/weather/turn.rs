//! When rain and snow begin and stop.

use jiff::{SignedDuration, Timestamp};

use super::{Forecast, Soon, WeatherHour};

/// So far ahead people want to know when the weather turns.
const AHEAD: SignedDuration = SignedDuration::from_hours(24);
/// Rain that stops for less than this comes and goes.
const BREAK: SignedDuration = SignedDuration::from_hours(3);
/// Nobody goes out between two showers that are closer than this.
const MOMENT: SignedDuration = SignedDuration::from_mins(20);

/// What rain and snow do in the next 24 hours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn<'a> {
    StaysDry,
    /// It is dry until then.
    Starts {
        at: Timestamp,
        /// What it is like from then on.
        hour: &'a WeatherHour,
    },
    Stops {
        at: Timestamp,
        /// It has short breaks before that.
        on_and_off: bool,
        /// When it begins once more.
        again: Option<Timestamp>,
    },
    Continues {
        on_and_off: bool,
    },
}

struct Step<'a> {
    from: Timestamp,
    is_wet: bool,
    hour: &'a WeatherHour,
}

impl Forecast {
    /// When rain or snow begins next, or when it stops. It goes by the symbols of the hours, because everybody sees
    /// those beside what is said here, and however little falls, both have to agree. The radar only says when exactly
    /// within an hour. None if nothing is known.
    pub fn turn(&self, now: Timestamp) -> Option<Turn<'_>> {
        let hours = self.hours.iter().filter(|hour| hour.until() > now && hour.from < now + AHEAD);
        let mut ahead = hours.flat_map(|hour| steps(hour, self.more.soon.as_ref(), now));
        if !ahead.next()?.is_wet {
            let starts = ahead.find(|step| step.is_wet);
            return Some(starts.map_or(Turn::StaysDry, |step| Turn::Starts { at: step.from, hour: step.hour }));
        }
        let (mut on_and_off, mut dry_from) = (false, None);
        for step in ahead {
            match dry_from {
                None if !step.is_wet => dry_from = Some(step.from),
                Some(at) if step.is_wet => {
                    let pause = step.from.duration_since(at);
                    if pause >= BREAK {
                        return Some(Turn::Stops { at, on_and_off, again: Some(step.from) });
                    }
                    on_and_off |= pause >= MOMENT;
                    dry_from = None;
                }
                _ => {}
            }
        }
        Some(match dry_from {
            Some(at) => Turn::Stops { at, on_and_off, again: None },
            None => Turn::Continues { on_and_off },
        })
    }
}

/// An hour in one step, or in those of the radar as far as it sees.
fn steps<'a>(hour: &'a WeatherHour, soon: Option<&Soon>, now: Timestamp) -> Vec<Step<'a>> {
    let step = |from, is_wet| Step { from, is_wet, hour };
    let begins = hour.from.max(now);
    let seen = soon.into_iter().flat_map(Soon::steps);
    let seen = seen.filter(|(from, _)| *from + Soon::STEP > begins && *from < hour.until());
    let mut steps: Vec<Step> = seen.map(|(from, rate)| step(from, rate >= Soon::WET)).collect();
    let Some(last) = steps.last() else { return vec![step(hour.from, hour.sky.is_wet())] };
    let until = last.from + Soon::STEP;
    if until < hour.until() {
        // What the hour promises is still to come, unless the radar has seen it already.
        let is_wet = last.is_wet || (hour.sky.is_wet() && !steps.iter().any(|step| step.is_wet));
        steps.push(step(until, is_wet));
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::Sky;

    /// Hours from noon on by whether it rains in them, and what the radar sees from 12:20 on.
    fn forecast(wet: &[bool], rates: &[f64]) -> Forecast {
        let noon: Timestamp = "2026-12-25T12:00:00Z".parse().unwrap();
        let hour = |(ahead, wet): (usize, &bool)| {
            let sky = if *wet { Sky::Rain } else { Sky::Cloudy };
            WeatherHour::new(noon + SignedDuration::from_hours(ahead as i64), 1, sky, 5.)
        };
        let mut forecast = Forecast::new("UTC", noon, wet.iter().enumerate().map(hour).collect(), vec![]);
        let from = noon + SignedDuration::from_mins(20);
        forecast.more.soon = (!rates.is_empty()).then(|| Soon { from, rates: rates.to_vec() });
        forecast
    }

    fn at(clock: &str) -> Timestamp {
        format!("2026-12-25T{clock}:00Z").parse().unwrap()
    }

    #[test]
    fn the_radar_says_when_exactly() {
        let now = at("12:22");
        let starts = |wet: &[bool], rates: &[f64]| match forecast(wet, rates).turn(now) {
            Some(Turn::Starts { at, .. }) => Some(at),
            _ => None,
        };
        assert_eq!(starts(&[false, true], &[]), Some(at("13:00")));
        assert_eq!(starts(&[true, false], &[0., 0., 0.4]), Some(at("12:30")));
        // Dry as far as the radar sees, and wet in the hour that comes after that.
        assert_eq!(starts(&[false, true], &[0.; 8]), Some(at("13:00")));

        let turn = |wet: &[bool], rates: &[f64]| {
            let forecast = forecast(wet, rates);
            match forecast.turn(now) {
                Some(Turn::Stops { at, on_and_off, again }) => (at, on_and_off, again),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(turn(&[true, false, false], &[]), (at("13:00"), false, None));
        assert_eq!(turn(&[true, false, false], &[1., 1., 0., 0., 0., 0.]), (at("12:30"), false, None));
        // Showers ten minutes apart are one, and those half an hour apart are not.
        assert_eq!(turn(&[true, false], &[1., 0., 0., 1., 0., 0., 0., 0.]), (at("12:40"), false, None));
        assert_eq!(turn(&[true, true, false], &[1., 0., 0., 0., 0., 0., 0., 0., 1., 0.]), (at("13:05"), true, None));
        assert_eq!(turn(&[true, false, false, false, false, true], &[1., 0.]).2, Some(at("17:00")));
    }
}
