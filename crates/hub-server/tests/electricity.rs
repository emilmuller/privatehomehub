//! What electricity costs, with a service that answers the way the one for Norway does.

mod common;

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use common::*;
use hub_client::protocol::{
    Location, ProblemCode,
    electricity::{Contract, GridFee, Pays, SaveContract},
};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use parking_lot::Mutex;
use serde_json::json;

/// The files that it was asked for, each with the name of who asked.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

/// Every hour costs as many kroner as the clock shows, and nobody knows about tomorrow yet.
async fn pretend_prices() -> (String, Asked) {
    async fn answer(
        State(asked): State<Asked>,
        Path((year, file)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        asked.lock().push((format!("{year}/{file}"), headers["user-agent"].to_str().unwrap().to_owned()));
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let day: Date = format!("{year}-{}", file.split_once('_').unwrap().0).parse().unwrap();
        if day > zone.to_datetime(Timestamp::now()).date() {
            return StatusCode::NOT_FOUND.into_response();
        }
        let begin = zone.to_timestamp(day.at(0, 0, 0, 0)).unwrap();
        let hour = |hour: i64| {
            let from = begin + SignedDuration::from_hours(hour);
            json!({ "NOK_per_kWh": hour as f64, "EUR_per_kWh": hour as f64 / 10., "EXR": 10.,
                "time_start": from, "time_end": from + SignedDuration::from_hours(1) })
        };
        Json((0..24).map(hour).collect::<Vec<_>>()).into_response()
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (address, asked) = (format!("http://{}", listener.local_addr().unwrap()), Asked::default());
    let app = Router::new().route("/norway/{year}/{file}", get(answer)).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (address, asked)
}

#[tokio::test]
async fn a_home_says_once_what_it_pays() {
    let (address, asked) = pretend_prices().await;
    let hub = TestHub::start_with(|config| config.electricity_service = Some(address)).await;
    let (emil, anna) = family(&hub).await;
    let place = "Storgata 12".to_owned();
    let home = Location { address: place, latitude: 58.15, longitude: 8., country: Some("NO".into()) };
    emil.set_location(&home).await.unwrap();
    let (from, until) =
        (Timestamp::now() - SignedDuration::from_hours(48), Timestamp::now() + SignedDuration::from_hours(48));
    let known = anna.electricity(from, until).await.unwrap();
    assert_eq!((known.contract, known.prices.len()), (None, 0));
    assert!(asked.lock().is_empty(), "nobody has to hear of a home that doesn't want to know");

    // It suggests what is usual there.
    let choices = emil.electricity_choices().await.unwrap();
    let mut contract = choices.usual[0].contract.clone();
    assert_eq!(contract.area(), Some("NO2"));
    (contract.markup, contract.support) = (0.05, None);
    contract.grid = GridFee { usual: 0.5, at_times: Vec::new() };
    let save = |contract: &Contract| SaveContract { contract: contract.clone(), also_before: false };
    assert_eq!(anna.save_electricity(&save(&contract)).await.map_err(refusal).unwrap_err(), ProblemCode::NotAllowed);
    let unknown = Contract { pays: Pays::Market { area: "Atlantis".into(), tax: 0. }, ..contract.clone() };
    assert_eq!(emil.save_electricity(&save(&unknown)).await.map_err(refusal).unwrap_err(), ProblemCode::Refused);
    emil.save_electricity(&save(&contract)).await.unwrap();

    let now = || Timestamp::now();
    let mut found = None;
    for _ in 0..100 {
        let known = anna.electricity(from, until).await.unwrap();
        found = known.prices.into_iter().find(|span| span.from <= now() && now() < span.until);
        if found.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let found = found.expect("the price of this hour");
    let hour = TimeZone::get("Europe/Oslo").unwrap().to_datetime(found.from).hour();
    assert!((found.electricity - f64::from(hour) * 1.25).abs() < 1e-6, "with taxes: {found:?}");
    assert!((found.price() - found.electricity - 0.55).abs() < 1e-6, "{found:?}");
    {
        let asked = asked.lock();
        assert!(asked.iter().all(|(file, who)| file.ends_with("_NO2.json") && who.starts_with("home-electricity/")));
    }

    // It survives a restart, and nobody is asked again for what is known.
    let count = asked.lock().iter().filter(|(file, _)| file.contains(&today())).count();
    let hub = hub.restart().await;
    let known = anna.electricity(from, until).await.unwrap();
    assert_eq!(known.contract.as_ref(), Some(&contract));
    assert!(known.prices.iter().any(|span| span.from <= now() && now() < span.until));
    assert_eq!(asked.lock().iter().filter(|(file, _)| file.contains(&today())).count(), count);

    // Only a device that is there can be the meter.
    let meter = Some(uuid::Uuid::from_u128(7));
    assert_eq!(emil.set_home_meter(meter).await.map_err(refusal).unwrap_err(), ProblemCode::Refused);
    assert_eq!(anna.set_home_meter(None).await.map_err(refusal).unwrap_err(), ProblemCode::NotAllowed);
    emil.set_home_meter(None).await.unwrap();

    emil.forget_electricity().await.unwrap();
    let known = anna.electricity(from, until).await.unwrap();
    assert_eq!((known.contract, known.prices.len()), (None, 0));
    hub.running.stop().await.unwrap();
}

fn today() -> String {
    TimeZone::get("Europe/Oslo").unwrap().to_datetime(Timestamp::now()).date().strftime("%m-%d").to_string()
}
