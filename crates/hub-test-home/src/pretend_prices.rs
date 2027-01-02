//! Prices for electricity that are made up, in the way the service for Norway tells them, for trying things out without
//! the internet. They are low at night and high in the morning and in the evening, and no day is like another. Those of
//! tomorrow are there from 13:00 on, as they really are.

use axum::{
    Json, Router,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde_json::{Value, json};

/// Runs for as long as the test home does. Returns its address.
pub async fn start() -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let app = Router::new().route("/norway/{year}/{file}", get(answer));
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(address)
}

/// A file is called `01-02_NO1.json`.
async fn answer(Path((year, file)): Path<(String, String)>) -> Response {
    let zone = TimeZone::get("Europe/Oslo").unwrap_or(TimeZone::UTC);
    let day = file.split_once('_').and_then(|(day, _)| format!("{year}-{day}").parse::<Date>().ok());
    let now = zone.to_datetime(Timestamp::now());
    let last = if now.hour() < 13 { now.date() } else { now.date().saturating_add(1.day()) };
    match day.filter(|day| *day <= last) {
        Some(day) => Json(prices(day, &zone)).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn prices(day: Date, zone: &TimeZone) -> Vec<Value> {
    const KRONER: f64 = 11.4;
    let start = |day: Date| zone.to_timestamp(day.at(0, 0, 0, 0)).unwrap_or_default();
    let (mut from, end) = (start(day), start(day.saturating_add(1.day())));
    // How windy it is in Denmark, so to speak.
    let of_day = (f64::from(day.day_of_year()) * 1.7).sin();
    let mut all = Vec::new();
    while from < end {
        let until = from + SignedDuration::from_hours(1);
        let hour = f64::from(zone.to_datetime(from).hour());
        let peak = |at: f64, width: f64| (-((hour - at) / width).powi(2)).exp();
        let euros = 0.045 + 0.02 * of_day + (0.05 + 0.025 * of_day) * (peak(8., 1.8) + 1.25 * peak(18., 2.4))
            - 0.018 * peak(3., 2.5);
        let round = |amount: f64| (amount * 100_000.).round() / 100_000.;
        all.push(json!({
            "NOK_per_kWh": round(euros * KRONER),
            "EUR_per_kWh": round(euros),
            "EXR": KRONER,
            "time_start": from,
            "time_end": until,
        }));
        from = until;
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_has_as_many_prices_as_hours() {
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let count = |day: &str| prices(day.parse().unwrap(), &zone).len();
        assert_eq!([count("2027-01-02"), count("2027-03-28"), count("2027-10-31")], [24, 23, 25]);
    }
}
