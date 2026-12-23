//! The weather, with a service that answers the way Yr does.

mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Uri},
    response::IntoResponse,
    routing::get,
};
use common::*;
use hub_client::protocol::{Location, ProblemCode, weather::Sky};
use jiff::{SignedDuration, Timestamp, Unit};
use serde_json::json;

/// What it was asked: the question and the name of who asked.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

async fn pretend_yr() -> (String, Asked) {
    async fn answer(State(asked): State<Asked>, uri: Uri, headers: HeaderMap) -> impl IntoResponse {
        let name = headers["user-agent"].to_str().unwrap().to_owned();
        asked.lock().unwrap().push((uri.query().unwrap_or_default().to_owned(), name));
        let start = Timestamp::now().round(Unit::Hour).unwrap() - SignedDuration::from_hours(1);
        let entry = |ahead| {
            json!({ "time": start + SignedDuration::from_hours(ahead), "data": {
                "instant": { "details": { "air_temperature": -3.0, "wind_speed": 5.0, "cloud_area_fraction": 90.0 } },
                "next_1_hours": { "summary": { "symbol_code": "heavysnow" },
                    "details": { "precipitation_amount": 1.0 } } } })
        };
        let hours: Vec<_> = (0..50).map(entry).collect();
        let answer = json!({ "properties": { "meta": { "updated_at": Timestamp::now() }, "timeseries": hours } });
        axum::Json(answer)
    }
    let asked = Asked::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/forecast", listener.local_addr().unwrap());
    let app = Router::new().route("/forecast", get(answer)).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (address, asked)
}

#[tokio::test]
async fn the_weather_is_asked_for_once_and_only_when_allowed() {
    let (address, asked) = pretend_yr().await;
    let hub = TestHub::start_with(|config| config.weather_service = Some(address)).await;
    let emil = owner(&hub).await;
    let home = Location { address: "Storgata 12".into(), latitude: 59.913_9, longitude: 10.752_2, country: None };
    emil.set_location(&home).await.unwrap();

    // Nobody outside hears of the home until the owner says so.
    assert_eq!(emil.forecast(None).await.unwrap(), None);
    assert_eq!(emil.forecast(Some((28.1, -15.4))).await.unwrap(), None);
    assert!(!emil.outside().await.unwrap().allowed && asked.lock().unwrap().is_empty());

    emil.allow_weather(true).await.unwrap();
    let (one, two) = tokio::join!(emil.forecast(None), emil.outside());
    let (forecast, outside) = (one.unwrap().unwrap(), two.unwrap().weather.unwrap());
    assert_eq!((forecast.time_zone.as_str(), forecast.hours.len()), ("Europe/Oslo", 50));
    assert_eq!((forecast.days[0].sky.kind, forecast.days[0].high), (Sky::Snow, -3.0));
    assert_eq!((outside.temperature, outside.snow, outside.rain), (-3.0, 1.0, 0.0));
    {
        // Several questions at once are one, which names neither the address nor the family.
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "lat=59.91&lon=10.75");
        assert!(asked[0].1.starts_with("PrivateHomeHub/") && !asked[0].1.contains('@'));
    }

    // Another place has clocks of its own.
    let canaries = emil.forecast(Some((28.1, -15.4))).await.unwrap().unwrap();
    assert_eq!(canaries.time_zone, "Atlantic/Canary");
    assert_eq!(emil.forecast(Some((99.0, 0.0))).await.map_err(refusal).unwrap_err(), ProblemCode::BadRequest);

    // What is known survives a restart.
    let hub = hub.restart().await;
    assert_eq!(emil.forecast(None).await.unwrap().unwrap().made_at, forecast.made_at);
    assert_eq!(asked.lock().unwrap().len(), 2);
    hub.running.stop().await.unwrap();
}
