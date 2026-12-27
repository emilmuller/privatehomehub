//! What there is to say about the weather on Home.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    front::{HomeKind, HomeSize},
    notices::{Thing, ThingKind},
    weather::{Forecast, Turn, WarningLevel, WeatherHour},
};
use jiff::{SignedDuration, Timestamp, civil::Date};

use crate::WeatherService;

/// So far ahead the weather is worth a word.
const AHEAD: SignedDuration = SignedDuration::from_hours(14);
/// In metres per second. From here on, wind carries things away.
const STORM: f64 = 20.;

impl Offers for WeatherService {
    fn name(&self) -> &'static str {
        "weather"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async {
            let Some(home) = self.0.home.location().await.map_err(|error| error.to_string())? else {
                return Ok(vec![]);
            };
            let forecast = self.at(home.latitude, home.longitude).await;
            Ok(forecast.and_then(|forecast| offer(&forecast, asked)).into_iter().collect())
        })
    }
}

fn offer(forecast: &Forecast, asked: &Asked) -> Option<Offer> {
    let now = forecast.at(asked.now)?;
    let ahead: Vec<&WeatherHour> =
        forecast.hours.iter().filter(|hour| hour.until() > asked.now && hour.from < asked.now + AHEAD).collect();
    let mut facts = vec![format!("Now {}, {}", degrees(now.temperature), now.sky.words().to_lowercase())];
    let changes = changes(forecast, now, asked);
    facts.extend(changes.clone());
    let warning = forecast.more.warnings_from(asked.now).find(|warning| warning.from < asked.now + AHEAD);
    let warning = warning.map(|warning| (warning.level, format!("{}: {}", warning.level.words(), warning.title)));
    facts.extend(warning.iter().map(|(_, words)| words.clone()));
    let whole = |name: &str, day: Date| {
        let day = forecast.day(day)?;
        Some(format!("{name} {} to {}, {}", degrees(day.low), degrees(day.high), day.sky.words().to_lowercase()))
    };
    facts.extend(whole("Today", asked.today()));
    facts.extend(asked.today().tomorrow().ok().and_then(|day| whole("Tomorrow", day)));

    let danger = ahead.iter().find(|hour| hour.sky.thunder || hour.gusts.unwrap_or(hour.wind) >= STORM);
    let (worth, why) = match (warning, danger, changes) {
        (Some((WarningLevel::Yellow, words)), _, _) => (Worth::Matters, words),
        (Some((WarningLevel::Orange, words)), _, _) => (Worth::Urgent, words),
        (Some((WarningLevel::Red, words)), _, _) => (Worth::Danger, words),
        (None, Some(hour), _) => {
            let what = if hour.sky.thunder { "Thunder" } else { "Strong wind" };
            (Worth::Matters, from(what, hour, asked))
        }
        (None, None, Some(change)) => (Worth::Useful, change),
        (None, None, None) if now.sky.is_wet() => (Worth::Useful, now.sky.words()),
        (None, None, None) => (Worth::Usual, "No rain in the next hours".into()),
    };
    let sizes = &[HomeSize::Medium, HomeSize::Small, HomeSize::Large];
    let offer = Offer::new(HomeKind::Weather, "Weather", sizes).facts(facts.join(". ")).worth(worth, why);
    Some(offer.tells([Thing::new(ThingKind::Weather, "")]))
}

fn degrees(celsius: f64) -> String {
    format!("{:.0}°C", celsius.round() + 0.)
}

fn from(what: &str, hour: &WeatherHour, asked: &Asked) -> String {
    if hour.from <= asked.now { format!("{what} now") } else { format!("{what} from {}", asked.clock(hour.from)) }
}

/// When it begins to rain or snow, or when it stops.
fn changes(forecast: &Forecast, now: &WeatherHour, asked: &Asked) -> Option<String> {
    let is_soon = |at: &Timestamp| *at < asked.now + AHEAD;
    match forecast.turn(asked.now)? {
        Turn::Starts { at, hour } if is_soon(&at) => Some(format!("{} from {}", hour.sky.words(), asked.clock(at))),
        Turn::Stops { at, on_and_off, again } if is_soon(&at) => {
            let how = if on_and_off { " on and off" } else { "" };
            let again = again.filter(is_soon).map(|again| format!(" and again from {}", asked.clock(again)));
            Some(format!("{}{how} until {}{}", now.sky.words(), asked.clock(at), again.unwrap_or_default()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::{Conditions, Sky, Strength};
    use jiff::tz::TimeZone;
    use uuid::Uuid;

    use super::*;

    /// Hours from noon on, by what falls in each of them.
    fn seen(falls: &[f64], change: impl Fn(&mut WeatherHour)) -> Offer {
        let noon: Timestamp = "2026-12-24T12:00:00Z".parse().unwrap();
        let hour = |(index, falls): (usize, &f64)| {
            let from = noon + SignedDuration::from_hours(index as i64);
            let kind = if *falls > 0. { Sky::Snow } else { Sky::Cloudy };
            let sky = Conditions { strength: Strength::Light, ..kind.into() };
            let mut hour =
                WeatherHour { precipitation: *falls, wind: 4., clouds: 1., ..WeatherHour::new(from, 1, sky, -0.2) };
            change(&mut hour);
            hour
        };
        let hours = falls.iter().enumerate().map(hour).collect();
        let forecast = Forecast::new("UTC", noon, hours, vec![]);
        let now = noon + SignedDuration::from_mins(20);
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true };
        offer(&forecast, &asked).unwrap()
    }

    #[test]
    fn says_what_changes() {
        let it = seen(&[0., 0., 0.6, 0.6, 0.], |_| {});
        assert_eq!(it.facts, "Now 0°C, cloudy. Light snow from 14:00");
        assert_eq!((it.worth, it.why.as_str()), (Worth::Useful, "Light snow from 14:00"));
        assert_eq!(seen(&[0.6, 0.6, 0.], |_| {}).why, "Light snow until 14:00");
        assert_eq!(seen(&[0.6, 0., 0.6, 0.], |_| {}).why, "Light snow on and off until 15:00");
        assert_eq!(seen(&[0.6, 0., 0., 0., 0.6], |_| {}).why, "Light snow until 13:00 and again from 16:00");
        assert_eq!(seen(&[0.6; 3], |_| {}).why, "Light snow");
        assert_eq!(seen(&[0.; 20], |_| {}).worth, Worth::Usual);
    }

    #[test]
    fn a_storm_matters() {
        let it = seen(&[0.; 5], |hour| hour.gusts = (hour.from.as_second() / 3600 % 24 >= 15).then_some(24.));
        assert_eq!((it.worth, it.why.as_str()), (Worth::Matters, "Strong wind from 15:00"));
    }
}
