//! The weather where the home is, for the picture of the house. Off until the owner wants it, because the hub then asks
//! a service on the internet about the area.

use std::{sync::Arc, time::Duration};

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use hub_home::Home;
use hub_live::{Live, To};
use hub_protocol::{AllowWeather, Outside, Weather};
use hub_vault::Vault;
use hub_web::{ApiError, Owner, SignedIn};
use reqwest::Client;
use serde::Deserialize;
use tokio::{sync::Mutex, time::Instant};

use crate::app::App;

/// Said when the owner allows or forbids it.
const WEATHER: &str = "weather";

pub fn router() -> Router<App> {
    Router::new().route("/home/weather", get(outside).put(allow))
}

async fn outside(
    State(vault): State<Vault>,
    State(home): State<Home>,
    State(forecast): State<Forecast>,
    _: SignedIn,
) -> Result<Json<Outside>, ApiError> {
    if !vault.weather_allowed().await? {
        return Ok(Json(Outside::default()));
    }
    let weather = match home.location().await? {
        Some(location) => forecast.now(Area::around(location.latitude, location.longitude)).await,
        None => None,
    };
    Ok(Json(Outside { allowed: true, weather }))
}

async fn allow(
    State(vault): State<Vault>,
    State(live): State<Live>,
    _: Owner,
    Json(AllowWeather { allowed }): Json<AllowWeather>,
) -> Result<StatusCode, ApiError> {
    vault.allow_weather(allowed).await?;
    live.tell(To::Everyone, WEATHER);
    Ok(StatusCode::NO_CONTENT)
}

/// The weather is the same for the whole neighbourhood, so nobody has to know the address. In tenths of a degree, which
/// are up to 11 km wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    latitude: i32,
    longitude: i32,
}

impl Area {
    fn around(latitude: f64, longitude: f64) -> Self {
        let tenths = |degrees: f64| (degrees * 10.0).round() as i32;
        Self { latitude: tenths(latitude), longitude: tenths(longitude) }
    }
}

/// Asks Open-Meteo, which is free for people at home and wants no account. All apps of a home share one answer.
#[derive(Clone)]
pub struct Forecast(Arc<Inner>);

struct Inner {
    http: Client,
    last: Mutex<Option<Answer>>,
}

#[derive(Clone, Copy)]
struct Answer {
    area: Area,
    weather: Option<Weather>,
    /// When the weather was like this.
    seen: Instant,
    /// When to ask again.
    next: Instant,
}

const OPEN_METEO: &str = "https://api.open-meteo.com/v1/forecast";
/// The service has something new this often.
const FRESH: Duration = Duration::from_secs(15 * 60);
const TRY_AGAIN: Duration = Duration::from_secs(3 * 60);
/// Weather older than this is no longer the weather.
const TOO_OLD: Duration = Duration::from_secs(2 * 60 * 60);

impl Forecast {
    pub fn new() -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent("PrivateHomeHub")
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self(Arc::new(Inner { http, last: Mutex::new(None) })))
    }

    /// `None` when the service does not answer. A picture without the weather is still a nice picture.
    async fn now(&self, area: Area) -> Option<Weather> {
        // Held while asking, so that several apps at once make one request.
        let mut last = self.0.last.lock().await;
        let now = Instant::now();
        let known = last.filter(|answer| answer.area == area);
        if let Some(answer) = known.filter(|answer| now < answer.next) {
            return answer.weather;
        }
        let answer = match self.ask(area).await {
            Ok(weather) => Answer { area, weather: Some(weather), seen: now, next: now + FRESH },
            Err(error) => {
                tracing::warn!(%error, "the weather service does not answer");
                let still = known.filter(|answer| now < answer.seen + TOO_OLD);
                Answer {
                    area,
                    weather: still.and_then(|answer| answer.weather),
                    seen: still.map_or(now, |answer| answer.seen),
                    next: now + TRY_AGAIN,
                }
            }
        };
        *last = Some(answer);
        answer.weather
    }

    async fn ask(&self, area: Area) -> reqwest::Result<Weather> {
        let degrees = |tenths: i32| format!("{:.1}", f64::from(tenths) / 10.0);
        let question = [
            ("latitude", degrees(area.latitude)),
            ("longitude", degrees(area.longitude)),
            ("current", "temperature_2m,weather_code,cloud_cover,snow_depth".into()),
        ];
        let answer = self.0.http.get(OPEN_METEO).query(&question).send().await?.error_for_status()?;
        Ok(answer.json::<Reply>().await?.current.into())
    }
}

#[derive(Deserialize)]
struct Reply {
    current: Current,
}

#[derive(Deserialize)]
struct Current {
    temperature_2m: f64,
    /// See [`what_falls`].
    weather_code: u8,
    /// In percent.
    cloud_cover: f64,
    /// In metres. Not every model knows it.
    snow_depth: Option<f64>,
}

impl From<Current> for Weather {
    fn from(current: Current) -> Self {
        let code = current.weather_code;
        let (rain, snow) = what_falls(code);
        Self {
            temperature: current.temperature_2m,
            clouds: (current.cloud_cover / 100.0).clamp(0.0, 1.0),
            rain,
            snow,
            fog: matches!(code, 45 | 48),
            thunder: matches!(code, 95..=99),
            // A dusting is gone before anybody sees it.
            snow_on_ground: current.snow_depth.map(|metres| metres >= 0.01),
        }
    }
}

/// How much rain and snow a code of the World Meteorological Organization stands for (WMO table 4677).
fn what_falls(code: u8) -> (f64, f64) {
    match code {
        51 | 56 => (0.15, 0.0),
        53 => (0.25, 0.0),
        55 | 57 => (0.35, 0.0),
        61 | 66 | 80 => (0.4, 0.0),
        63 | 81 => (0.65, 0.0),
        65 | 67 | 82 | 95..=99 => (1.0, 0.0),
        71 | 77 => (0.0, 0.35),
        73 | 85 => (0.0, 0.6),
        75 | 86 => (0.0, 1.0),
        _ => (0.0, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_the_service_is_understood() {
        let reply: Reply = serde_json::from_str(
            r#"{"latitude":59.9,"longitude":10.8,"utc_offset_seconds":0,"timezone":"GMT","elevation":14.0,
                "current_units":{"time":"iso8601","interval":"seconds","temperature_2m":"°C","weather_code":"wmo code",
                    "cloud_cover":"%","snow_depth":"m"},
                "current":{"time":"2026-12-22T23:45","interval":900,"temperature_2m":-3.2,"weather_code":73,
                    "cloud_cover":100,"snow_depth":0.12}}"#,
        )
        .unwrap();
        let weather = Weather::from(reply.current);
        assert_eq!((weather.temperature, weather.clouds, weather.rain), (-3.2, 1.0, 0.0));
        assert!(weather.snow > 0.5 && weather.snow_on_ground == Some(true) && !weather.fog);
    }

    #[test]
    fn nobody_learns_the_address() {
        assert_eq!(Area::around(59.9139, 10.7522), Area { latitude: 599, longitude: 108 });
        assert_eq!(Area::around(-33.8688, 151.2093), Area { latitude: -339, longitude: 1512 });
    }
}
