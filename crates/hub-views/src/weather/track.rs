//! Where every hour of a forecast is on a strip that goes from the past to the last day. An hour is as wide as it needs
//! to be to read it, and six hours further ahead are not much wider. A moment is in seconds since 1970, so that it can
//! slide from one hour to the next.

use std::ops::Range;

use hub_dates::sun_on;
use hub_protocol::weather::{Forecast, Lights, More, SunDay, WeatherHour};
use hub_sky::Weather;
use jiff::{Timestamp, tz::TimeZone};

use super::{in_the_sky, with_radar};

/// How wide one hour is, and one step of six.
pub const HOUR: f32 = 46.;
const LONG: f32 = 78.;

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub hour: WeatherHour,
    pub left: f32,
    pub width: f32,
}

impl Step {
    /// In seconds.
    fn from(&self) -> f64 {
        self.hour.from.as_second() as f64
    }

    fn long(&self) -> f64 {
        f64::from(self.hour.hours) * 3600.
    }

    pub fn middle(&self) -> f64 {
        self.from() + self.long() / 2.
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    pub steps: Vec<Step>,
    pub more: More,
}

impl Track {
    pub fn of(forecast: &Forecast) -> Self {
        let mut left = 0.;
        let step = |hour: &WeatherHour| {
            let width = if hour.hours == 1 { HOUR } else { LONG };
            left += width;
            Step { hour: hour.clone(), left: left - width, width }
        };
        Self { steps: forecast.hours.iter().map(step).collect(), more: forecast.more.clone() }
    }

    /// The step at a moment, or the nearest one.
    pub fn index(&self, at: f64) -> usize {
        self.steps.partition_point(|step| step.from() <= at).saturating_sub(1)
    }

    pub fn step(&self, at: f64) -> Option<&Step> {
        self.steps.get(self.index(at))
    }

    /// From the first moment to the last.
    pub fn ends(&self) -> Option<(f64, f64)> {
        let (first, last) = (self.steps.first()?, self.steps.last()?);
        Some((first.from(), last.from() + last.long()))
    }

    pub fn width(&self) -> f32 {
        self.steps.last().map_or(0., |step| step.left + step.width)
    }

    pub fn across(&self, at: f64) -> f32 {
        let Some(step) = self.step(at) else { return 0. };
        step.left + step.width * ((at - step.from()) / step.long()) as f32
    }

    pub fn moment(&self, across: f32) -> f64 {
        let at = self.steps.partition_point(|step| step.left <= across).saturating_sub(1);
        let Some(step) = self.steps.get(at) else { return 0. };
        let moment = step.from() + step.long() * f64::from((across - step.left) / step.width);
        self.ends().map_or(moment, |(first, last)| moment.clamp(first, last))
    }

    /// Those that can be seen between two places on the strip.
    pub fn between(&self, left: f32, right: f32) -> &[Step] {
        let from = self.steps.partition_point(|step| step.left + step.width < left);
        let to = self.steps.partition_point(|step| step.left < right);
        &self.steps[from.min(to)..to]
    }

    /// From every sunset to the next sunrise, as places on the strip.
    pub fn nights(
        &self,
        (left, right): (f32, f32),
        zone: &TimeZone,
        (latitude, longitude): (f64, f64),
    ) -> Vec<Range<f32>> {
        let Some((first, last)) = self.ends() else { return Vec::new() };
        let (from, to) = (timestamp(self.moment(left).max(first)), timestamp(self.moment(right).min(last)));
        let mut nights: Vec<Range<Timestamp>> = Vec::new();
        let mut dark_from = Some(from);
        let Ok(mut day) = zone.to_datetime(from).date().yesterday() else { return Vec::new() };
        while day <= zone.to_datetime(to).date() {
            match sun_on(day, zone, latitude, longitude) {
                SunDay::Rises { rise, set } => {
                    nights.extend(dark_from.map(|from| from..rise));
                    dark_from = Some(set);
                }
                SunDay::StaysUp => dark_from = None,
                SunDay::StaysDown => dark_from = dark_from.or(Some(from)),
            }
            let Ok(next) = day.tomorrow() else { break };
            day = next;
        }
        nights.extend(dark_from.map(|from| from..to));
        let seen = nights.into_iter().map(|night| night.start.max(from)..night.end.min(to));
        seen.filter(|night| night.start < night.end)
            .map(|night| self.across(seconds(night.start))..self.across(seconds(night.end)))
            .collect()
    }

    /// The weather for the sky at a moment, with what the radar and the sun say about it.
    pub fn weather(&self, at: f64) -> Weather {
        let (weather, moment) = (self.forecast(at), timestamp(at));
        let rate = self.more.soon.as_ref().and_then(|soon| soon.at(moment));
        let weather = match (rate, self.step(at)) {
            (Some(rate), Some(step)) => with_radar(weather, &step.hour, rate),
            _ => weather,
        };
        // Weak ones are for cameras. The eye hardly sees them.
        let lights = self.lights(at);
        let seen = ((lights - 0.1) / 0.35).clamp(0., 1.);
        Weather { aurora: (lights * seen * seen * (3. - 2. * seen)) as f32, ..weather }
    }

    /// How strong the northern lights are, on their way from one step of three hours to the next.
    fn lights(&self, at: f64) -> f64 {
        let half = Lights::LONG.as_secs_f64() / 2.;
        let strength = |at: f64| self.more.lights_at(timestamp(at)).map(|lights| (lights.strength, lights.from));
        let Some((here, from)) = strength(at - half) else { return strength(at).map_or(0., |(here, _)| here) };
        let Some((next, _)) = strength(at + half) else { return here };
        let far = (at - half - seconds(from)) / (half * 2.);
        here + (next - here) * far.clamp(0., 1.)
    }

    /// The forecast alone, on its way from one hour to the next.
    fn forecast(&self, at: f64) -> Weather {
        let index = self.index(at);
        let Some(step) = self.steps.get(index) else { return Weather::default() };
        let far = (((at - step.from()) / step.long()) as f32).clamp(0., 1.);
        let here = in_the_sky(&step.hour);
        let Some(next) = self.steps.get(index + 1).map(|step| in_the_sky(&step.hour)) else { return here };
        // Clouds come and go slowly. Rain belongs to the whole hour, and only changes at its end.
        let soon = ((far - 0.75) * 4.).max(0.);
        let slowly = here.towards(next, far);
        let falls = here.towards(next, soon);
        Weather { rain: falls.rain, snow: falls.snow, thunder: falls.thunder, fog: falls.fog, ..slowly }
    }
}

pub fn seconds(moment: Timestamp) -> f64 {
    moment.as_millisecond() as f64 / 1000.
}

pub fn timestamp(seconds: f64) -> Timestamp {
    Timestamp::from_millisecond((seconds * 1000.) as i64).unwrap_or(Timestamp::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::Sky;
    use jiff::SignedDuration;

    use super::*;

    const START: &str = "2026-12-24T10:00:00Z";

    fn track() -> Track {
        let mut from: Timestamp = START.parse().unwrap();
        let mut hour = |hours: u8, kind, precipitation| {
            let hour = WeatherHour { precipitation, wind: 2., clouds: 0.5, ..WeatherHour::new(from, hours, kind, 3.) };
            from += SignedDuration::from_hours(hours.into());
            hour
        };
        let hours = vec![hour(1, Sky::Clear, 0.), hour(1, Sky::Rain, 2.), hour(6, Sky::Rain, 6.)];
        Track::of(&Forecast::new("UTC", START.parse().unwrap(), hours, vec![]))
    }

    #[test]
    fn every_moment_has_a_place() {
        let (track, start) = (track(), seconds(START.parse().unwrap()));
        assert_eq!(track.across(start + 1800.), HOUR / 2.);
        assert_eq!(track.across(start + 5. * 3600.), HOUR * 2. + LONG / 2.);
        for hours in [0., 0.7, 1.5, 3.1, 7.9] {
            let at = start + hours * 3600.;
            assert!((track.moment(track.across(at)) - at).abs() < 2., "{hours}");
        }
        assert_eq!(track.moment(-50.), start);
        assert_eq!(track.moment(9000.), start + 8. * 3600.);
        assert_eq!(track.between(HOUR + 1., HOUR * 2. + 1.).len(), 2);
        assert_eq!(Track::default().across(start), 0.);
    }

    #[test]
    fn rain_starts_with_its_hour() {
        let (track, start) = (track(), seconds(START.parse().unwrap()));
        assert_eq!(track.weather(start + 1800.).rain, 0.);
        assert_eq!(track.weather(start + 3600.).rain, 2.);
        // Six millimetres in six hours.
        assert_eq!(track.weather(start + 5. * 3600.).rain, 1.);
    }
    #[test]
    fn nights_begin_and_end_with_the_sun() {
        let hours = (0..48).map(|ahead| {
            let from = START.parse::<Timestamp>().unwrap() + SignedDuration::from_hours(ahead);
            WeatherHour::new(from, 1, Sky::Clear, 3.)
        });
        let track = Track::of(&Forecast::new("UTC", START.parse().unwrap(), hours.collect(), vec![]));
        let nights = |place| track.nights((0., track.width()), &TimeZone::UTC, place);
        assert_eq!(nights((59.9, 10.7)).len(), 2, "{:?}", nights((59.9, 10.7)));
        assert_eq!(nights((78.2, 15.6)), [0. ..track.width()], "the sun doesn't come up at all");
        assert_eq!(nights((-77.8, 166.7)), [], "nor go down");
    }
}
