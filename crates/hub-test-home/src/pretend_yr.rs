//! Weather that is made up, in the way Yr tells it, for trying things out without the internet. It is a bit of
//! everything, and different at every place. The same with everything else that the hub asks for: the rain of the next
//! minutes, warnings, three weeks, the air, the sea and the sun.

use std::{collections::HashMap, f64::consts::TAU};

use axum::{
    Json, Router,
    extract::Query,
    http::{
        StatusCode,
        header::{EXPIRES, LAST_MODIFIED},
    },
    response::{IntoResponse, Response},
    routing::get,
};
use hub_dates::sun_height;
use jiff::{SignedDuration, Timestamp, Unit, fmt::rfc2822::DateTimePrinter, tz::TimeZone};
use serde_json::{Value, json};

/// Everything is made up from the moment and a place in degrees north and east. `None` where the real ones know nothing.
type MakeUp = fn(Timestamp, f64, f64) -> Option<Value>;

const SERVICES: [(&str, i64, MakeUp); 7] = [
    ("/locationforecast/2.0/complete", 30, forecast),
    ("/nowcast/2.0/complete", 5, soon),
    ("/metalerts/2.0/current.json", 10, |now, _, _| Some(warnings(now))),
    ("/subseasonal/1.0/complete", 600, weeks),
    ("/airqualityforecast/0.1/", 600, air),
    ("/oceanforecast/2.0/complete", 600, sea),
    ("/products/noaa-planetary-k-index-forecast.json", 60, |now, _, _| Some(sun(now))),
];

/// Runs for as long as the test home does. Returns its address.
pub async fn start() -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let app = SERVICES.into_iter().fold(Router::new(), |app, (path, minutes, make_up)| {
        let answer =
            move |Query(asked): Query<HashMap<String, String>>| async move { answer(&asked, minutes, make_up) };
        app.route(path, get(answer))
    });
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(address)
}

fn answer(asked: &HashMap<String, String>, minutes: i64, make_up: MakeUp) -> Response {
    let degrees = |name| asked.get(name).and_then(|degrees| degrees.parse().ok()).unwrap_or_default();
    let now = Timestamp::now();
    let Some(made_up) = make_up(now, degrees("lat"), degrees("lon")) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let as_header = |at: &Timestamp| DateTimePrinter::new().timestamp_to_rfc9110_string(at).unwrap_or_default();
    let expires = now + SignedDuration::from_mins(minutes);
    ([(EXPIRES, as_header(&expires)), (LAST_MODIFIED, as_header(&now))], Json(made_up)).into_response()
}

fn is_nordic(latitude: f64, longitude: f64) -> bool {
    (54.0..72.0).contains(&latitude) && (4.0..32.0).contains(&longitude)
}

fn tenths(number: f64) -> f64 {
    (number * 10.0).round() / 10.0
}

/// The same all day long, so that a home that was lost in one hour and restored in the next one has the same weather.
fn forecast(now: Timestamp, latitude: f64, longitude: f64) -> Option<Value> {
    let start = midnight(now)?;
    let mut entries = Vec::new();
    let mut ahead = 0;
    while ahead < 9 * 24 {
        // After three days in steps of six hours.
        let hours = if ahead < 72 { 1 } else { 6 };
        entries.push(entry(start + SignedDuration::from_hours(ahead), hours, latitude, longitude));
        ahead += hours;
    }
    Some(json!({ "type": "Feature", "properties": { "meta": { "updated_at": now }, "timeseries": entries } }))
}

fn midnight(now: Timestamp) -> Option<Timestamp> {
    TimeZone::UTC.to_timestamp(TimeZone::UTC.to_datetime(now).date().at(0, 0, 0, 0)).ok()
}

fn entry(time: Timestamp, hours: i64, latitude: f64, longitude: f64) -> Value {
    let wave = |long: f64, shift: f64| ((time.as_second() as f64 / 3600.0 / long + shift) * TAU).sin();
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
    let wind = 3.5 + 2.5 * wave(41.0, 0.4);
    let period = json!({
        "summary": { "symbol_code": symbol },
        "details": {
            "precipitation_amount": tenths(falls * hours as f64),
            "probability_of_precipitation": tenths((clouds * 0.4 + falls * 40.0).min(99.0)),
            "probability_of_thunder": tenths(falls * 14.0),
            "air_temperature_max": tenths(temperature + 1.5),
            "air_temperature_min": tenths(temperature - 1.5),
        },
    });
    json!({ "time": time, "data": {
        "instant": { "details": {
            "air_temperature": tenths(temperature),
            "apparent_air_temperature": tenths(temperature - wind * 0.7),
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

/// A shower that begins in a quarter of an hour, and another one behind it.
fn soon(now: Timestamp, latitude: f64, longitude: f64) -> Option<Value> {
    if !is_nordic(latitude, longitude) {
        return None;
    }
    let start = Timestamp::from_second(now.as_second().div_euclid(300) * 300).ok()?;
    let entry = |step: i32| {
        let minutes = f64::from(step * 5);
        let shower = |from: f64, long: f64, most: f64| {
            let inside = ((minutes - from) / long).clamp(0.0, 1.0);
            (inside * TAU / 2.0).sin() * most
        };
        let rate = shower(12.0, 38.0, 3.4) + shower(62.0, 24.0, 1.2);
        json!({ "time": start + SignedDuration::from_mins(5) * step,
            "data": { "instant": { "details": { "precipitation_rate": tenths(rate) } } } })
    };
    let entries: Vec<_> = (0..23).map(entry).collect();
    Some(json!({ "type": "Feature", "properties": {
        "meta": { "updated_at": now, "radar_coverage": "ok" }, "timeseries": entries } }))
}

/// One in the south of Norway, and two of them in the north, one of which begins tomorrow.
fn warnings(now: Timestamp) -> Value {
    let hours = |hours| now + SignedDuration::from_hours(hours);
    let around = |[west, south, east, north]: [f64; 4]| {
        json!({ "type": "Polygon", "coordinates":
            [[[west, south], [east, south], [east, north], [west, north], [west, south]]] })
    };
    let warning =
        |event: &str, name: &str, level: &str, area: &str, place, [from, until]: [i64; 2], words: [&str; 3]| {
            json!({ "type": "Feature", "geometry": around(place), "when": { "interval": [hours(from), hours(until)] },
            "properties": {
                "id": format!("pretend.{event}"), "area": area, "event": event, "eventAwarenessName": name,
                "awareness_level": level, "eventEndingTime": hours(until), "status": "Actual",
                "description": words[0], "consequences": words[1], "instruction": words[2],
                "web": "https://www.met.no/vaer-og-klima/ekstremvaervarsler-og-andre-farevarsler",
            } })
        };
    let south = [4.0, 57.5, 13.0, 62.5];
    let north = [11.0, 66.0, 31.0, 71.5];
    json!({ "type": "FeatureCollection", "lang": "en", "features": [
        warning("snow", "Heavy snow", "2; yellow; Moderate", "Eastern Norway", south, [-2, 16], [
            "Locally 10 to 20 cm of snow is expected in 12 hours. Most of it falls above 200 metres.",
            "Difficult driving conditions. Longer travel times, and some delays for buses and trains.",
            "Allow extra time for travel. Use winter tyres and drive carefully.",
        ]),
        warning("wind", "Strong wind gusts", "3; orange; Severe", "Troms and Finnmark", north, [-1, 11], [
            "Westerly storm with gusts of 35 to 43 m/s in exposed places. Decreasing tomorrow morning.",
            "Loose objects can be blown away. Trees can fall, and bridges and ferries can close.",
            "Secure loose objects. Avoid unnecessary travel.",
        ]),
        warning("blowingSnow", "Blowing snow", "2; yellow; Moderate", "Mountains in Troms", north, [20, 34], [
            "Strong wind and snow give poor visibility in the mountains.",
            "Roads can close at short notice.",
            "Check the road conditions before you leave.",
        ]),
    ] })
}

fn weeks(now: Timestamp, latitude: f64, longitude: f64) -> Option<Value> {
    if !is_nordic(latitude, longitude) {
        return None;
    }
    let today = midnight(now)?;
    let entry = |ahead: i64| {
        let time = today + SignedDuration::from_hours(24 * ahead);
        let day = ahead as f64;
        let usual = 27.0 - (latitude - (-10.0)).abs().powf(1.12) * 0.24;
        // No two days are quite alike.
        let uneven = 2.4 * ((day * 2.3).sin() + (day * 4.1 + latitude).cos());
        let middle = usual + 4.5 * (day / 9.0 * TAU + longitude).sin() - day * 0.12 + uneven;
        let (low, high, unsure) = (middle - 2.6, middle + 2.2, 0.8 + day * 0.28);
        let wetness = ((day / 5.3 + latitude).sin() + 0.4 * (day * 2.1).cos()).max(0.0);
        json!({ "time": time, "data": { "next_24_hours": { "details": {
            "air_temperature_min": tenths(low), "air_temperature_max": tenths(high),
            "air_temperature_min_percentile_10": tenths(low - unsure),
            "air_temperature_max_percentile_90": tenths(high + unsure),
            "precipitation_amount": tenths(wetness * 6.0),
            "probability_of_precipitation": tenths((22.0 + wetness * 60.0).min(98.0)),
            "probability_of_frost": tenths((50.0 - low * 12.0).clamp(0.0, 100.0)),
        } } } })
    };
    // The real one says more than its name promises, too.
    let entries: Vec<_> = (1..=26).map(entry).collect();
    Some(json!({ "type": "Feature", "properties": { "meta": { "updated_at": now }, "timeseries": entries } }))
}

/// Good most of the time, and not in the rush hours.
fn air(now: Timestamp, latitude: f64, longitude: f64) -> Option<Value> {
    if !is_nordic(latitude, longitude) {
        return None;
    }
    let start = now.round(Unit::Hour).ok()? - SignedDuration::from_hours(2);
    let hour = |ahead: i64| {
        let from = start + SignedDuration::from_hours(ahead);
        let clock = (from.as_second() / 3600 % 24) as f64;
        let index = 1.4 + 1.7 * (-((clock - 15.0) / 4.0).powi(2)).exp();
        json!({ "from": from, "to": from, "variables": { "AQI": { "value": index, "units": "1" } } })
    };
    Some(json!({ "data": { "time": (0..48).map(hour).collect::<Vec<_>>() } }))
}

/// It is never far from any place where the real one knows the sea.
fn sea(now: Timestamp, latitude: f64, longitude: f64) -> Option<Value> {
    if !is_nordic(latitude, longitude) {
        return None;
    }
    let start = now.round(Unit::Hour).ok()? - SignedDuration::from_hours(1);
    let entry = |ahead: i64| {
        let height = 0.7 + 0.5 * (ahead as f64 / 31.0 * TAU).sin();
        json!({ "time": start + SignedDuration::from_hours(ahead), "data": { "instant": { "details": {
            "sea_water_temperature": 5.8, "sea_surface_wave_height": tenths(height) } } } })
    };
    let entries: Vec<_> = (0..120).map(entry).collect();
    Some(json!({ "type": "Feature", "geometry": { "type": "Point", "coordinates": [longitude, latitude - 0.03] },
        "properties": { "meta": { "updated_at": now }, "timeseries": entries } }))
}

/// A storm on the sun that is strongest in the coming night.
fn sun(now: Timestamp) -> Value {
    let start = now.as_second().div_euclid(3 * 3600) * 3 * 3600 - 24 * 3600;
    let hours = |step: i64| {
        let from = Timestamp::from_second(start + step * 3 * 3600).unwrap_or(now);
        let kp = 2.0 + 4.7 * (-((step as f64 - 10.0) / 5.0).powi(2)).exp();
        let is_over = from + SignedDuration::from_hours(3) <= now;
        json!({ "time_tag": TimeZone::UTC.to_datetime(from), "kp": (kp * 3.0).round() / 3.0,
            "observed": if is_over { "observed" } else { "predicted" }, "noaa_scale": null })
    };
    json!((0..32).map(hours).collect::<Vec<_>>())
}
