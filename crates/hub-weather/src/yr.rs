//! Speaks with the service behind Yr, Locationforecast 2.0 of the Norwegian Meteorological Institute. It is free, knows
//! every place on Earth, and wants to be asked no more often than it has something new.

use std::time::Duration;

use hub_protocol::weather::{CloudLayers, Conditions, Sky, Strength, WeatherHour};
use jiff::{SignedDuration, Timestamp, fmt::rfc2822};
use reqwest::{
    Client, Response, StatusCode,
    header::{EXPIRES, HeaderName, IF_MODIFIED_SINCE, LAST_MODIFIED},
};
use serde::Deserialize;

use crate::area::Area;

pub const YR: &str = "https://api.met.no/weatherapi/locationforecast/2.0/complete";

/// Says what it is, as the service asks, and nothing about whose home it is.
const NAME: &str = concat!("PrivateHomeHub/", env!("CARGO_PKG_VERSION"));

pub struct Yr {
    http: Client,
    address: String,
}

pub enum Answer {
    New {
        hours: Vec<WeatherHour>,
        made_at: Timestamp,
        last_modified: Option<String>,
        next: Option<Timestamp>,
    },
    /// Nothing has changed since the last time.
    Same {
        next: Option<Timestamp>,
    },
    /// It does not want to be asked by us, or not so often.
    Refused(StatusCode),
}

impl Yr {
    pub fn new(address: String) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent(NAME)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self { http, address })
    }

    pub async fn ask(&self, area: Area, last_modified: Option<&str>) -> reqwest::Result<Answer> {
        let place = [("lat", format!("{:.2}", area.latitude())), ("lon", format!("{:.2}", area.longitude()))];
        let mut request = self.http.get(&self.address).query(&place);
        if let Some(last) = last_modified {
            request = request.header(IF_MODIFIED_SINCE, last);
        }
        let response = request.send().await?;
        let next = header(&response, EXPIRES).and_then(|text| rfc2822::parse(&text).ok()).map(|at| at.timestamp());
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(Answer::Same { next }),
            status @ (StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS) => return Ok(Answer::Refused(status)),
            _ => {}
        }
        let response = response.error_for_status()?;
        let last_modified = header(&response, LAST_MODIFIED);
        let Reply { properties } = response.json().await?;
        Ok(Answer::New { made_at: properties.meta.updated_at, hours: properties.hours(), last_modified, next })
    }
}

fn header(response: &Response, name: HeaderName) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

#[derive(Deserialize)]
struct Reply {
    properties: Properties,
}

#[derive(Deserialize)]
struct Properties {
    meta: Meta,
    timeseries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Meta {
    updated_at: Timestamp,
}

#[derive(Deserialize)]
struct Entry {
    time: Timestamp,
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    instant: Instant,
    next_1_hours: Option<Period>,
    next_6_hours: Option<Period>,
}

#[derive(Deserialize)]
struct Instant {
    details: Now,
}

#[derive(Deserialize)]
struct Now {
    air_temperature: f64,
    cloud_area_fraction: Option<f64>,
    cloud_area_fraction_low: Option<f64>,
    cloud_area_fraction_medium: Option<f64>,
    cloud_area_fraction_high: Option<f64>,
    fog_area_fraction: Option<f64>,
    relative_humidity: Option<f64>,
    ultraviolet_index_clear_sky: Option<f64>,
    wind_from_direction: Option<f64>,
    wind_speed: Option<f64>,
    wind_speed_of_gust: Option<f64>,
}

#[derive(Deserialize)]
struct Period {
    summary: Summary,
    #[serde(default)]
    details: Fallen,
}

#[derive(Deserialize)]
struct Summary {
    symbol_code: String,
}

#[derive(Deserialize, Default)]
struct Fallen {
    air_temperature_max: Option<f64>,
    air_temperature_min: Option<f64>,
    precipitation_amount: Option<f64>,
    probability_of_precipitation: Option<f64>,
}

/// From percent.
fn part(percent: Option<f64>) -> f64 {
    (percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0)
}

impl Now {
    fn layers(&self) -> Option<CloudLayers> {
        let any = self.cloud_area_fraction_low.or(self.cloud_area_fraction_medium).or(self.cloud_area_fraction_high);
        any.map(|_| CloudLayers {
            low: part(self.cloud_area_fraction_low),
            middle: part(self.cloud_area_fraction_medium),
            high: part(self.cloud_area_fraction_high),
            fog: part(self.fog_area_fraction),
        })
    }
}

impl Properties {
    fn hours(self) -> Vec<WeatherHour> {
        let mut found: Vec<WeatherHour> = Vec::with_capacity(self.timeseries.len());
        for Entry { time, data } in self.timeseries {
            let (hours, period) = match (data.next_1_hours, data.next_6_hours) {
                (Some(period), _) => (1, period),
                (None, Some(period)) => (6, period),
                // The very end, where only the temperature is known.
                (None, None) => continue,
            };
            // The last hours before the steps get longer can already speak for six of them.
            if let Some(last) = found.last_mut() {
                let room = time.duration_since(last.from).as_hours().clamp(1, 6) as u8;
                last.hours = last.hours.min(room);
            }
            let (now, fallen) = (data.instant.details, period.details);
            let Some((sky, night)) = read_symbol(&period.summary.symbol_code) else {
                tracing::warn!(symbol = period.summary.symbol_code, "Yr has a new symbol for the weather");
                continue;
            };
            found.push(WeatherHour {
                from: time,
                hours,
                sky,
                night,
                temperature: now.air_temperature,
                precipitation: fallen.precipitation_amount.unwrap_or(0.0),
                chance: fallen.probability_of_precipitation,
                wind: now.wind_speed.unwrap_or(0.0),
                gusts: now.wind_speed_of_gust,
                wind_from: now.wind_from_direction,
                clouds: part(now.cloud_area_fraction),
                layers: now.layers(),
                humidity: now.relative_humidity,
                uv: now.ultraviolet_index_clear_sky,
                range: (hours == 6).then_some(fallen.air_temperature_min.zip(fallen.air_temperature_max)).flatten(),
            });
        }
        found
    }
}

/// Reads a name such as `lightrainshowersandthunder_night`, and whether it is night then.
fn read_symbol(code: &str) -> Option<(Conditions, bool)> {
    let (name, light) = code.split_once('_').unwrap_or((code, "day"));
    let (name, thunder) = name.strip_suffix("andthunder").map_or((name, false), |name| (name, true));
    let (name, showers) = name.strip_suffix("showers").map_or((name, false), |name| (name, true));
    // Two of the names are misspelled, and stay that way because programs rely on them.
    let name = name
        .strip_prefix("lights")
        .filter(|rest| matches!(*rest, "sleet" | "snow"))
        .map_or(name, |rest| if rest == "sleet" { "lightsleet" } else { "lightsnow" });
    let (name, strength) = if let Some(rest) = name.strip_prefix("light") {
        (rest, Strength::Light)
    } else if let Some(rest) = name.strip_prefix("heavy") {
        (rest, Strength::Heavy)
    } else {
        (name, Strength::Normal)
    };
    let kind = match name {
        "clearsky" => Sky::Clear,
        "fair" => Sky::Fair,
        "partlycloudy" => Sky::PartlyCloudy,
        "cloudy" => Sky::Cloudy,
        "fog" => Sky::Fog,
        "rain" => Sky::Rain,
        "sleet" => Sky::Sleet,
        "snow" => Sky::Snow,
        _ => return None,
    };
    // The sun does not rise at all in the polar twilight, so none should be drawn.
    Some((Conditions { kind, strength, showers, thunder }, light != "day"))
}

/// How long to wait when the service does not say, or says something odd.
pub fn sensible(next: Option<Timestamp>, now: Timestamp) -> Timestamp {
    let (soonest, latest) = (now + SignedDuration::from_mins(10), now + SignedDuration::from_hours(6));
    next.unwrap_or(now + SignedDuration::from_mins(30)).clamp(soonest, latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_is_understood() {
        // The whole list of the service.
        for name in "clearsky cloudy fair fog heavyrain heavyrainandthunder heavyrainshowers \
                     heavyrainshowersandthunder heavysleet heavysleetandthunder heavysleetshowers \
                     heavysleetshowersandthunder heavysnow heavysnowandthunder heavysnowshowers \
                     heavysnowshowersandthunder lightrain lightrainandthunder lightrainshowers \
                     lightrainshowersandthunder lightsleet lightsleetandthunder lightsleetshowers lightsnow \
                     lightsnowandthunder lightsnowshowers lightssleetshowersandthunder lightssnowshowersandthunder \
                     partlycloudy rain rainandthunder rainshowers rainshowersandthunder sleet sleetandthunder \
                     sleetshowers sleetshowersandthunder snow snowandthunder snowshowers snowshowersandthunder"
            .split_whitespace()
        {
            for light in ["", "_day", "_night", "_polartwilight"] {
                let (sky, night) = read_symbol(&format!("{name}{light}")).expect(name);
                assert_eq!(night, matches!(light, "_night" | "_polartwilight"));
                assert_eq!(sky.thunder, name.ends_with("thunder"), "{name}");
                assert_eq!(sky.showers, name.contains("showers"), "{name}");
                assert_eq!(sky.strength == Strength::Light, name.starts_with("light"), "{name}");
            }
        }
        let words = |code| read_symbol(code).unwrap().0.words();
        assert_eq!(words("lightssnowshowersandthunder"), "Light snow showers and thunder");
        assert_eq!(words("heavyrain"), "Heavy rain");
        assert_eq!(read_symbol("frogs_day"), None);
    }

    #[test]
    fn an_answer_is_understood() {
        let answer = r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[10.75,59.91,14]},"properties":{
            "meta":{"updated_at":"2026-12-23T09:21:33Z","units":{"air_temperature":"celsius"}},"timeseries":[
            {"time":"2026-12-23T10:00:00Z","data":{
                "instant":{"details":{"air_temperature":-3.2,"cloud_area_fraction":100.0,"cloud_area_fraction_low":95.0,
                    "cloud_area_fraction_high":40.0,"relative_humidity":88.1,
                    "wind_from_direction":20.5,"wind_speed":2.4,"wind_speed_of_gust":6.0,"fog_area_fraction":0.0}},
                "next_12_hours":{"summary":{"symbol_code":"snow","symbol_confidence":"certain"},"details":{}},
                "next_1_hours":{"summary":{"symbol_code":"lightsnow"},
                    "details":{"precipitation_amount":0.4,"probability_of_precipitation":71.0}},
                "next_6_hours":{"summary":{"symbol_code":"snow"},"details":{"precipitation_amount":3.1}}}},
            {"time":"2026-12-23T11:00:00Z","data":{"instant":{"details":{"air_temperature":-3.0}},
                "next_6_hours":{"summary":{"symbol_code":"cloudy"},"details":{"precipitation_amount":0.0}}}},
            {"time":"2026-12-23T12:00:00Z","data":{"instant":{"details":{"air_temperature":-2.0,"wind_speed":3.0}},
                "next_6_hours":{"summary":{"symbol_code":"partlycloudy_night"},"details":{"air_temperature_max":-1.0,
                    "air_temperature_min":-6.0,"precipitation_amount":0.0}}}},
            {"time":"2026-12-23T18:00:00Z","data":{"instant":{"details":{"air_temperature":-5.0}}}}]}}"#;
        let Reply { properties } = serde_json::from_str(answer).unwrap();
        let hours = properties.hours();
        assert_eq!(hours.iter().map(|hour| hour.hours).collect::<Vec<_>>(), [1, 1, 6]);
        assert_eq!((hours[0].temperature, hours[0].precipitation, hours[0].chance), (-3.2, 0.4, Some(71.0)));
        assert_eq!((hours[0].sky.kind, hours[0].sky.strength, hours[0].clouds), (Sky::Snow, Strength::Light, 1.0));
        let layers = CloudLayers { low: 0.95, middle: 0.0, high: 0.4, fog: 0.0 };
        assert_eq!((hours[0].layers, hours[1].layers), (Some(layers), None));
        assert_eq!((hours[2].range, hours[2].night), (Some((-6.0, -1.0)), true));
    }

    #[test]
    fn the_service_is_never_asked_too_often() {
        let now: Timestamp = "2026-12-23T10:00:00Z".parse().unwrap();
        let after = |next| (sensible(next, now).as_second() - now.as_second()) / 60;
        assert_eq!(after(Some(now)), 10);
        assert_eq!(after(Some(now + SignedDuration::from_mins(31))), 31);
        assert_eq!(after(None), 30);
        // The way it says so.
        assert_eq!(rfc2822::parse("Wed, 23 Dec 2026 10:00:00 GMT").unwrap().timestamp(), now);
    }
}
