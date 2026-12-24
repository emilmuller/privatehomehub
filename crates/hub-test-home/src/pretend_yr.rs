//! Weather that is made up, in the way Yr tells it, for trying things out without the internet. It is a bit of
//! everything, and different at every place.

use std::f64::consts::TAU;

use axum::{
    Json, Router,
    extract::Query,
    http::header::{EXPIRES, LAST_MODIFIED},
    response::IntoResponse,
    routing::get,
};
use hub_dates::sun_height;
use jiff::{SignedDuration, Timestamp, Unit, fmt::rfc2822::DateTimePrinter};
use serde_json::{Value, json};

/// Runs for as long as the test home does. Returns its address.
pub async fn start() -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}/complete", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, Router::new().route("/complete", get(answer))).await });
    Ok(address)
}

async fn answer(Query(place): Query<std::collections::HashMap<String, f64>>) -> impl IntoResponse {
    let degrees = |name| place.get(name).copied().unwrap_or_default();
    let now = Timestamp::now();
    let as_header = |at: &Timestamp| DateTimePrinter::new().timestamp_to_rfc9110_string(at).unwrap_or_default();
    let headers = [(EXPIRES, as_header(&(now + SignedDuration::from_mins(30)))), (LAST_MODIFIED, as_header(&now))];
    (headers, Json(forecast(now, degrees("lat"), degrees("lon"))))
}

fn forecast(now: Timestamp, latitude: f64, longitude: f64) -> Value {
    let start = now.round(Unit::Hour).unwrap_or(now) - SignedDuration::from_hours(1);
    let mut entries = Vec::new();
    let mut ahead = 0;
    while ahead < 9 * 24 {
        let time = start + SignedDuration::from_hours(ahead);
        // From here on in steps of six hours, which begin at midnight, six, twelve and so on.
        let long = ahead >= 56 && time.as_second() % (6 * 3600) == 0;
        let hours = if long { 6 } else { 1 };
        entries.push(entry(time, hours, ahead as f64, latitude, longitude));
        ahead += hours;
    }
    json!({ "type": "Feature", "properties": { "meta": { "updated_at": now }, "timeseries": entries } })
}

fn entry(time: Timestamp, hours: i64, ahead: f64, latitude: f64, longitude: f64) -> Value {
    let wave = |long: f64, shift: f64| ((ahead / long + shift) * TAU).sin();
    let sun = (time.as_second() as f64 / 3600.0 + longitude / 15.0).rem_euclid(24.0);
    let day = -(sun / 24.0 * TAU).cos();
    // Warm at the equator, and cold where it is winter now.
    let usual = 27.0 - (latitude - (-10.0)).abs().powf(1.12) * 0.24;
    let temperature = usual + 3.5 * day + 4.0 * wave(90.0, latitude / 7.0);
    let wetness = wave(67.0, longitude / 11.0) + 0.45 * wave(13.0, 0.2);
    let clouds = (55.0 + 60.0 * wetness).clamp(0.0, 100.0);
    let falls = (wetness - 0.55).max(0.0) * 2.6;
    let height = sun_height(time, latitude, longitude);
    let light = if height > -0.8 { "day" } else { "night" };
    let kind = if temperature < 0.0 {
        "snow"
    } else if temperature < 1.5 {
        "sleet"
    } else {
        "rain"
    };
    let symbol = match (falls, clouds) {
        (falls, _) if falls > 1.9 => format!("heavy{kind}"),
        (falls, _) if falls > 0.8 => kind.to_owned(),
        (falls, _) if falls > 0.0 => format!("light{kind}showers_{light}"),
        (_, clouds) if clouds > 85.0 => "cloudy".to_owned(),
        (_, clouds) if clouds > 45.0 => format!("partlycloudy_{light}"),
        (_, clouds) if clouds > 20.0 => format!("fair_{light}"),
        _ => format!("clearsky_{light}"),
    };
    let tenths = |number: f64| (number * 10.0).round() / 10.0;
    let wind = 3.5 + 2.5 * wave(41.0, 0.4);
    let period = json!({
        "summary": { "symbol_code": symbol },
        "details": {
            "precipitation_amount": tenths(falls * hours as f64),
            "probability_of_precipitation": tenths((clouds * 0.4 + falls * 40.0).min(99.0)),
            "air_temperature_max": tenths(temperature + 1.5),
            "air_temperature_min": tenths(temperature - 1.5),
        },
    });
    json!({ "time": time, "data": {
        "instant": { "details": {
            "air_temperature": tenths(temperature),
            "cloud_area_fraction": tenths(clouds),
            "cloud_area_fraction_low": tenths(clouds * (0.75 + 0.25 * wave(29.0, 0.6))),
            "cloud_area_fraction_medium": tenths((clouds * 0.7 * wave(19.0, 0.1)).max(0.0)),
            "cloud_area_fraction_high": tenths((45.0 + 50.0 * wave(23.0, 0.3)).max(0.0)),
            "fog_area_fraction": if falls == 0.0 && (5.0..8.0).contains(&sun) { 35.0 } else { 0.0 },
            "relative_humidity": 78.0,
            "ultraviolet_index_clear_sky": tenths(height.to_radians().sin().max(0.0) * 8.0),
            "wind_from_direction": (200.0 + 90.0 * wave(120.0, 0.0)).rem_euclid(360.0),
            "wind_speed": tenths(wind),
            "wind_speed_of_gust": tenths(wind * 1.9),
        }},
        (if hours == 6 { "next_6_hours" } else { "next_1_hours" }): period,
    }})
}
