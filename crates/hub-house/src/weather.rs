//! The weather at home, for the automations and the rooms.
//!
//! The hub asks a weather service, because the smart home has nothing to do with the internet, and sends what it knows. The
//! hours that are over go into the history: that says what the rules would have done last week, and how fast a room gets
//! warm when it's cold outside.

use std::{collections::BTreeMap, time::Duration};

use hub_automations::WeatherHour as Hour;
use hub_history::{HistoryError, Kind, Moment, Reading, Series};
use hub_protocol::weather::WeatherHour;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value as Json, json};
use tokio::time::{MissedTickBehavior, interval};

use crate::{
    SmartHome, SmartHomeError,
    automations::offset,
    learning::{DAYS, Learned, STEP, Step},
};

/// How it is called in the history, where devices have their ids.
pub(crate) const WEATHER: &str = "weather";
const TEMPERATURE: &str = "temperature";
/// A new hour begins at some time in between.
const LOOK_EVERY: Duration = Duration::from_secs(300);
/// In times of that. Each room has some seconds of work for a small computer.
const LEARN_EVERY: u32 = 12;
/// How warm it will be outside on average in so many hours counts for how fast a room gets warm.
const SOON: SignedDuration = SignedDuration::from_hours(6);
/// What a thermostat of a room is called in its values, see `RoomThermostat` in `packages/home`.
const ACTIVE_TARGET: &str = "activeTarget";

/// The values of an hour, as the history has them.
fn values(hour: &Hour) -> [(&'static str, &'static str, Option<f64>); 5] {
    [
        (TEMPERATURE, "°C", Some(hour.temperature)),
        ("precipitation", "mm", Some(hour.precipitation)),
        ("wind", "m/s", Some(hour.wind)),
        ("gusts", "m/s", hour.gusts),
        ("clouds", "%", Some(hour.clouds)),
    ]
}

fn series(name: &str, unit: &str) -> Series {
    Series { device: WEATHER.into(), name: name.into(), unit: Some(unit.into()), kind: Kind::Holds }
}

/// For the automations, in the order of the time.
pub(crate) fn hours(all: &[WeatherHour]) -> Vec<Hour> {
    let hour = |hour: &WeatherHour| Hour {
        from: hour.from.as_millisecond(),
        until: hour.until().as_millisecond(),
        temperature: hour.temperature,
        precipitation: hour.precipitation / f64::from(hour.hours.max(1)),
        wind: hour.wind,
        gusts: hour.gusts,
        clouds: hour.clouds * 100.0,
    };
    all.iter().map(hour).collect()
}

impl SmartHome {
    /// How the weather is and will be, from now on. Without hours, nobody knows.
    pub fn set_weather(&self, all: &[WeatherHour]) -> Result<(), SmartHomeError> {
        let hours = hours(all);
        // It holds while the hub is gone.
        self.0.store.keep_rules(WEATHER, &all)?;
        self.0.rules.weather.write().clone_from(&hours);
        self.keep_weather(Timestamp::now());
        self.run()?.weather(hours);
        Ok(())
    }

    /// Puts the hours that have begun into the history.
    fn keep_weather(&self, now: Timestamp) {
        let (history, all) = (&self.0.history, self.0.rules.weather.read());
        let now = now.as_millisecond();
        for (place, (name, unit, _)) in values(&Hour::default()).into_iter().enumerate() {
            let series = series(name, unit);
            let mut last = history.latest(&series);
            for hour in all.iter().filter(|hour| hour.from <= now) {
                let known = last.as_ref().map_or(i64::MIN, |last| last.at.as_millisecond());
                let reading = values(hour)[place].2.map_or(Reading::Nothing, Reading::Number);
                if hour.until <= known || last.as_ref().is_some_and(|last| last.reading == reading) {
                    continue;
                }
                // After a break or with a newer forecast, it begins in the middle of an hour.
                let Ok(at) = Timestamp::from_millisecond(hour.from.max(known.saturating_add(1))) else { continue };
                history.record(&series, at, reading.clone());
                last = Some(Moment { at, reading });
            }
        }
        // Nobody knows what comes after the last hour.
        let end = all.last().map_or(now, |last| last.until.min(now));
        if all.last().is_none_or(|last| last.until <= now)
            && let Ok(end) = Timestamp::from_millisecond(end)
        {
            history.silent(WEATHER, end);
        }
    }

    /// How the weather was, for rules that live through it once more.
    pub(crate) fn past_weather(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Hour>, HistoryError> {
        let hour = SignedDuration::from_hours(1);
        let count = (to.duration_since(from).as_hours() + 1).unsigned_abs() as usize;
        let to = from + hour * i32::try_from(count).unwrap_or(i32::MAX);
        let mut all = Vec::new();
        for (name, unit, _) in values(&Hour::default()) {
            all.push(self.0.history.graph(&series(name, unit), from, to, count)?);
        }
        let begin = from.as_millisecond();
        let hours = (0..count).filter_map(|index| {
            let mut values = all.iter().map(|one| one.get(index)?.numbers.map(|numbers| numbers.average));
            let mut next = || values.next().flatten();
            let from = begin + index as i64 * hour.as_millis() as i64;
            let until = from + hour.as_millis() as i64;
            let (temperature, precipitation, wind, gusts, clouds) = (next()?, next()?, next()?, next(), next()?);
            Some(Hour { from, until, temperature, precipitation, wind, gusts, clouds })
        });
        Ok(hours.collect())
    }

    /// Keeps the weather, and learns how fast each room gets warm, for as long as the home is there.
    pub async fn learn(self) {
        let home = std::sync::Arc::downgrade(&self.0);
        drop(self);
        let mut look = interval(LOOK_EVERY);
        look.set_missed_tick_behavior(MissedTickBehavior::Delay);
        for count in 0_u32.. {
            look.tick().await;
            let Some(home) = home.upgrade().map(SmartHome) else { return };
            home.keep_weather(Timestamp::now());
            // The first time when the automations have been there for a while.
            if count % LEARN_EVERY == 1 {
                let learned = tokio::task::spawn_blocking(move || home.look_back(Timestamp::now())).await;
                if let Ok(Err(error)) = learned {
                    tracing::warn!(%error, "The history doesn't say how fast the rooms get warm");
                }
            }
        }
    }

    /// Tells the rooms what the history says about them.
    fn look_back(&self, now: Timestamp) -> Result<(), SmartHomeError> {
        let run = self.run()?;
        let outside = self.outside_soon(now);
        let mut all: BTreeMap<String, Json> = BTreeMap::new();
        for (_, id, rows, _) in self.0.rules.virtuals() {
            let Some(first) = rows.first() else { continue };
            let learned = self.learned(&id.to_string(), outside, now)?;
            if learned != Learned::default() {
                all.insert(first.key.clone(), json!(learned));
            }
        }
        run.learned(all);
        Ok(())
    }

    fn outside_soon(&self, now: Timestamp) -> Option<f64> {
        let (from, to) = (now.as_millisecond(), (now + SOON).as_millisecond());
        let all = self.0.rules.weather.read();
        let held = all.iter().map(|hour| (hour.temperature, (hour.until.min(to) - hour.from.max(from)).max(0) as f64));
        let (sum, time) = held.fold((0.0, 0.0), |(sum, time), (one, held)| (sum + one * held, time + held));
        // To half a degree, so that the rooms don't hear of it each time.
        (time > 0.0).then(|| (sum / time * 2.0).round() / 2.0)
    }

    /// What the history says about one room, and nothing for everything else.
    fn learned(&self, device: &str, outside: Option<f64>, now: Timestamp) -> Result<Learned, HistoryError> {
        let (history, zone) = (&self.0.history, self.0.rules.zone());
        let recorded = history.series(device);
        let named = |name: &str| recorded.iter().find(|series| series.name == name);
        let (Some(inside), Some(target)) = (named("temperature"), named(ACTIVE_TARGET)) else {
            return Ok(Learned::default());
        };
        let count = DAYS * 24 * 60 / STEP;
        let step = SignedDuration::from_mins(STEP as i64);
        let from = now - SignedDuration::from_hours(24 * DAYS as i64);
        let averages = |series: &Series| {
            let columns = history.graph(series, from, now, count)?;
            Ok::<_, HistoryError>(columns.into_iter().map(|one| one.numbers.map(|numbers| numbers.average)).collect())
        };
        let (inside, target): (Vec<Option<f64>>, Vec<_>) = (averages(inside)?, averages(target)?);
        let outside_then: Vec<Option<f64>> = averages(&series(TEMPERATURE, "°C"))?;
        let works = |name: &str| named(name).map_or_else(|| Ok(Vec::new()), averages);
        let (heats, cools) = (works("isHeating")?, works("isCooling")?);
        let steps: Vec<Step> = (0..count)
            .map(|index| {
                let at = (from + step * index as i32).as_millisecond();
                let minute = (at.div_euclid(60_000) + i64::from(offset(&zone, at))).rem_euclid(24 * 60);
                let at = |all: &[Option<f64>]| all.get(index).copied().flatten();
                Step {
                    inside: at(&inside),
                    outside: at(&outside_then),
                    target: at(&target),
                    heats: at(&heats).unwrap_or_default(),
                    cools: at(&cools).unwrap_or_default(),
                    is_night: !(7 * 60..22 * 60).contains(&minute),
                }
            })
            .collect();
        Ok(Learned::of(&steps, outside))
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::Sky;

    use super::*;

    const HOUR: SignedDuration = SignedDuration::from_hours(1);

    /// The whole hour that it is now.
    fn this_hour() -> Timestamp {
        let now = Timestamp::now().as_second();
        Timestamp::from_second(now - now % 3600).unwrap()
    }

    fn hour(from: Timestamp, temperature: f64) -> WeatherHour {
        WeatherHour { wind: 4.0, ..WeatherHour::new(from, 1, Sky::Cloudy, temperature) }
    }

    #[tokio::test]
    async fn the_weather_goes_into_the_history_hour_by_hour() {
        let folder = tempfile::tempdir().unwrap();
        let home = SmartHome::open(folder.path()).unwrap();
        home.start_rules().unwrap();
        let now = this_hour();
        let at = |hours: i32| now + HOUR * hours;
        let forecast: Vec<_> = (-3..3).map(|one| hour(at(one), f64::from(one.min(1)))).collect();
        home.set_weather(&forecast).unwrap();
        home.keep_weather(Timestamp::now());
        let past = |from: i32, to: i32| {
            let all = home.past_weather(at(from), at(to)).unwrap();
            all.into_iter().map(|hour| (hour.temperature, hour.wind, hour.gusts)).collect::<Vec<_>>()
        };
        assert_eq!(past(-4, -1), [(-3.0, 4.0, None), (-2.0, 4.0, None), (-1.0, 4.0, None)], "nothing is known before");
        assert_eq!(home.outside_soon(at(0)), Some(0.5), "in the next hours that are known");
        // After the next start it's still there, also without the hub. Nobody knows what comes after the forecast.
        home.stop_rules();
        drop(home);
        let home = SmartHome::open(folder.path()).unwrap();
        home.start_rules().unwrap();
        home.keep_weather(at(5));
        let moments = home.0.history.moments(&series(TEMPERATURE, "°C"), at(0), at(9), 10).unwrap();
        let is_known = |from: i32| {
            let one = moments.iter().rev().find(|one| one.at <= at(from)).unwrap();
            (one.at == at(from), one.reading.clone())
        };
        assert_eq!(is_known(1), (true, Reading::Number(1.0)));
        assert_eq!(is_known(3), (true, Reading::Silence));
        home.set_weather(&[]).unwrap();
        assert_eq!(home.outside_soon(at(0)), None);
    }

    #[tokio::test]
    async fn a_room_is_known_from_its_history() {
        let folder = tempfile::tempdir().unwrap();
        let home = SmartHome::open(folder.path()).unwrap();
        let now = this_hour();
        let record = |name: &str, unit: Option<&str>, minutes: i64, reading: Reading| {
            let series =
                Series { device: "room".into(), name: name.into(), unit: unit.map(Into::into), kind: Kind::Holds };
            home.0.history.record(&series, now - SignedDuration::from_mins(minutes), reading);
        };
        assert_eq!(home.learned("room", None, now).unwrap(), Learned::default());
        // On four days it gets 3° warmer in two hours.
        for day in (1..5).rev().map(|day| day * 24 * 60) {
            record(ACTIVE_TARGET, Some("°C"), day, Reading::Number(21.0));
            record("isHeating", None, day, Reading::YesOrNo(true));
            for step in 0..=12 {
                record("temperature", Some("°C"), day - step * 10, Reading::Number(18.0 + step as f64 / 4.0));
            }
            record("isHeating", None, day - 120, Reading::YesOrNo(false));
            record("temperature", Some("°C"), day - 12 * 60, Reading::Number(18.0));
        }
        let heat = home.learned("room", None, now).unwrap().heat.unwrap();
        assert!((1.4..1.6).contains(&heat.gain), "{heat:?}");
    }
}
