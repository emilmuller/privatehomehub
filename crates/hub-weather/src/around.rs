//! What the Meteorological Institute knows about some places only: the rain of the next minutes, the next three weeks, the
//! air and the sea.

use hub_protocol::weather::{Air, LaterDay, Sea, Soon};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};

use crate::{
    area::Area,
    met::{Met, Part},
};

/// The radar has a new picture every five minutes.
const EVERY_PICTURE: SignedDuration = SignedDuration::from_mins(5);
const FEW_HOURS: SignedDuration = SignedDuration::from_hours(3);
/// The sea that is closest to a place further inland than this is not its sea, in degrees north.
const COAST: f64 = 0.12;

/// All of it for one place, as it is in its file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Around {
    pub soon: Part<Soon>,
    pub weeks: Part<Vec<LaterDay>>,
    pub air: Part<Vec<Air>>,
    pub sea: Part<Vec<Sea>>,
}

impl Around {
    pub fn is_due(&self, now: Timestamp, is_watched: bool) -> bool {
        let next = [self.weeks.next, self.air.next, self.sea.next].into_iter().min().unwrap_or(now);
        next <= now || (is_watched && self.soon.next <= now)
    }

    /// Asks again for what is due, and for the rain of the next minutes only while somebody looks. Says whether there is
    /// anything new.
    pub async fn renew(&mut self, met: &Met, area: Area, is_watched: bool) -> bool {
        let at = |path| format!("{}/{path}", met.services.met);
        let (place, Self { soon, weeks, air, sea }) = (Some(area), self);
        let soon =
            async { is_watched && soon.renew(met, at("nowcast/2.0/complete"), place, EVERY_PICTURE, read_soon).await };
        let weeks = weeks.renew(met, at("subseasonal/1.0/complete"), place, FEW_HOURS, read_weeks);
        let air = air.renew(met, at("airqualityforecast/0.1/"), place, FEW_HOURS, read_air);
        let sea =
            sea.renew(met, at("oceanforecast/2.0/complete"), place, FEW_HOURS, move |reply| read_sea(reply, area));
        let (soon, weeks, air, sea) = tokio::join!(soon, weeks, air, sea);
        soon || weeks || air || sea
    }
}

/// How the Meteorological Institute answers for a point, in all of its newer services.
#[derive(Deserialize)]
struct Reply<D> {
    #[serde(default)]
    geometry: Option<Geometry>,
    properties: Properties<D>,
}

#[derive(Deserialize)]
struct Geometry {
    /// East comes first.
    coordinates: Vec<f64>,
}

#[derive(Deserialize)]
struct Properties<D> {
    #[serde(default)]
    meta: Meta,
    #[serde(default = "Vec::new")]
    timeseries: Vec<Entry<D>>,
}

#[derive(Deserialize, Default)]
struct Meta {
    radar_coverage: Option<String>,
}

#[derive(Deserialize)]
struct Entry<D> {
    time: Timestamp,
    data: D,
}

#[derive(Deserialize)]
struct Now<D> {
    instant: Details<D>,
}

#[derive(Deserialize)]
struct Details<D> {
    details: D,
}

#[derive(Deserialize)]
struct Falls {
    precipitation_rate: Option<f64>,
}

fn read_soon(reply: Reply<Now<Falls>>) -> Option<Soon> {
    let Properties { meta, timeseries } = reply.properties;
    if meta.radar_coverage.is_some_and(|coverage| coverage != "ok") {
        return None;
    }
    let from = timeseries.first()?.time;
    let rates = timeseries.iter().map_while(|entry| entry.data.instant.details.precipitation_rate).collect::<Vec<_>>();
    (rates.len() > 1).then_some(Soon { from, rates })
}

#[derive(Deserialize)]
struct Whole {
    next_24_hours: Option<Details<Day>>,
}

#[derive(Deserialize)]
struct Day {
    air_temperature_min: f64,
    air_temperature_max: f64,
    air_temperature_min_percentile_10: Option<f64>,
    air_temperature_max_percentile_90: Option<f64>,
    precipitation_amount: Option<f64>,
    probability_of_precipitation: Option<f64>,
    probability_of_frost: Option<f64>,
}

fn read_weeks(reply: Reply<Whole>) -> Option<Vec<LaterDay>> {
    let days = reply.properties.timeseries.into_iter().filter_map(|Entry { time, data }| {
        let day = data.next_24_hours?.details;
        let (low, high) = (day.air_temperature_min, day.air_temperature_max);
        let range = (
            day.air_temperature_min_percentile_10.unwrap_or(low).min(low),
            day.air_temperature_max_percentile_90.unwrap_or(high).max(high),
        );
        Some(LaterDay {
            // They all begin at midnight in Greenwich, and mean the day of that name.
            day: TimeZone::UTC.to_datetime(time).date(),
            low,
            high,
            range,
            precipitation: day.precipitation_amount.unwrap_or(0.0),
            chance: day.probability_of_precipitation,
            frost: day.probability_of_frost,
        })
    });
    Some(days.collect::<Vec<_>>()).filter(|days| !days.is_empty())
}

#[derive(Deserialize)]
struct Quality {
    data: Hours,
}

#[derive(Deserialize)]
struct Hours {
    time: Vec<Hour>,
}

#[derive(Deserialize)]
struct Hour {
    from: Timestamp,
    variables: Variables,
}

#[derive(Deserialize)]
struct Variables {
    #[serde(rename = "AQI")]
    index: Option<Value>,
}

#[derive(Deserialize)]
struct Value {
    value: f64,
}

fn read_air(reply: Quality) -> Option<Vec<Air>> {
    let hours = reply.data.time.into_iter();
    let hours = hours.filter_map(|hour| Some(Air { from: hour.from, index: hour.variables.index?.value }));
    Some(hours.collect::<Vec<_>>()).filter(|hours| !hours.is_empty())
}

#[derive(Deserialize)]
struct Water {
    sea_water_temperature: Option<f64>,
    sea_surface_wave_height: Option<f64>,
}

fn read_sea(reply: Reply<Now<Water>>, area: Area) -> Option<Vec<Sea>> {
    // It answers for the closest water, wherever that is.
    let [longitude, latitude, ..] = reply.geometry?.coordinates[..] else { return None };
    let (north, east) = (latitude - area.latitude(), longitude - area.longitude());
    if north.hypot(east * area.latitude().to_radians().cos()) > COAST {
        return None;
    }
    let hours = reply.properties.timeseries.into_iter().filter_map(|Entry { time, data }| {
        let Water { sea_water_temperature: temperature, sea_surface_wave_height: waves } = data.instant.details;
        temperature.or(waves)?;
        Some(Sea { from: time, temperature, waves })
    });
    Some(hours.collect::<Vec<_>>()).filter(|hours| !hours.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read<R: serde::de::DeserializeOwned>(text: &str) -> R {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_rain_of_the_next_minutes_is_understood() {
        let answer = |coverage: &str| {
            format!(
                r#"{{"type":"Feature","geometry":{{"type":"Point","coordinates":[10.75,59.91,3]}},"properties":{{
                "meta":{{"updated_at":"2026-12-21T13:02:09Z","radar_coverage":"{coverage}"}},"timeseries":[
                {{"time":"2026-12-21T13:05:00Z","data":{{"instant":{{"details":{{"air_temperature":3.3,
                    "precipitation_rate":0.0}}}},"next_1_hours":{{"summary":{{"symbol_code":"rain"}},
                    "details":{{"precipitation_amount":0.4}}}}}}}},
                {{"time":"2026-12-21T13:10:00Z","data":{{"instant":{{"details":{{"precipitation_rate":1.4}}}}}}}}]}}}}"#
            )
        };
        let soon = read_soon(read(&answer("ok"))).unwrap();
        assert_eq!((soon.from.to_string().as_str(), soon.rates), ("2026-12-21T13:05:00Z", vec![0.0, 1.4]));
        assert_eq!(read_soon(read(&answer("no coverage"))), None);
    }

    #[test]
    fn three_weeks_are_understood() {
        let answer = r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[10.75,59.91,3]},"properties":{
            "meta":{"updated_at":"2026-12-25T11:33:51Z"},"timeseries":[{"time":"2026-12-26T00:00:00Z","data":{
            "next_24_hours":{"details":{"air_temperature_max":7.6,"air_temperature_max_percentile_90":9.4,
            "air_temperature_min":5.3,"air_temperature_min_percentile_10":3.1,"precipitation_amount":1.6,
            "probability_of_frost":0.0,"probability_of_precipitation":100.0}},"next_7_days":{"details":{}}}}]}}"#;
        let days = read_weeks(read(answer)).unwrap();
        assert_eq!((days[0].day.to_string().as_str(), days[0].range), ("2026-12-26", (3.1, 9.4)));
        assert_eq!((days[0].low, days[0].high, days[0].chance), (5.3, 7.6, Some(100.0)));
    }

    #[test]
    fn the_air_and_the_sea_are_understood() {
        let answer = r#"{"meta":{"reftime":"2026-12-25T06:00:00Z"},"data":{"time":[{"from":"2026-12-25T06:00:00Z",
            "to":"2026-12-25T06:00:00Z","reason":{"variables":[],"sources":[]},
            "variables":{"AQI":{"value":1.56,"units":"1"},"pm10_concentration":{"value":3.4,"units":"ug/m3"}}}]}}"#;
        let air = read_air(read(answer)).unwrap();
        assert_eq!((air[0].index, air[0].words()), (1.56, "Good"));

        let answer = r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[10.6993,59.8774]},"properties":{
            "meta":{"updated_at":"2026-11-05T03:09:23Z"},"timeseries":[{"time":"2026-11-05T03:00:00Z","data":{
            "instant":{"details":{"sea_surface_wave_height":0.2,"sea_water_temperature":8.6}}}}]}}"#;
        let sea = read_sea(read(answer), Area::around(59.91, 10.75)).unwrap();
        assert_eq!((sea[0].temperature, sea[0].waves), (Some(8.6), Some(0.2)));
        // Lillehammer has no sea.
        assert_eq!(read_sea(read(answer), Area::around(61.11, 10.47)), None);
    }
}
