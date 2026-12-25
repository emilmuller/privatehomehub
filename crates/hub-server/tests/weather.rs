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
use hub_client::{
    Session,
    protocol::{
        Location, ProblemCode,
        calendar::{AgendaRequest, CalendarContent, Look},
        weather::Sky,
    },
};
use jiff::{SignedDuration, Timestamp, ToSpan, Unit};
use serde_json::json;

/// What it was asked for: the path with the question, and the name of who asked.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

async fn pretend_yr() -> (String, Asked) {
    async fn answer(State(asked): State<Asked>, uri: Uri, headers: HeaderMap) -> impl IntoResponse {
        let name = headers["user-agent"].to_str().unwrap().to_owned();
        asked.lock().unwrap().push((uri.to_string(), name));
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
    async fn warnings(State(asked): State<Asked>, uri: Uri) -> impl IntoResponse {
        asked.lock().unwrap().push((uri.to_string(), String::new()));
        let around = |north: f64, east: f64| {
            json!([[
                [east - 1., north - 1.],
                [east + 1., north - 1.],
                [east + 1., north + 1.],
                [east - 1., north + 1.]
            ]])
        };
        let warning = |id: &str, outline| {
            let (from, until) = (Timestamp::now(), Timestamp::now() + SignedDuration::from_hours(9));
            json!({ "geometry": { "type": "Polygon", "coordinates": outline }, "when": { "interval": [from, until] },
                "properties": { "id": id, "area": "Here", "event": "snow", "awareness_level": "3; orange; Severe",
                    "eventAwarenessName": "Heavy snow", "description": "Much of it. And wind.", "status": "Actual" } })
        };
        axum::Json(json!({ "features": [warning("oslo", around(59.9, 10.7)), warning("bodo", around(67.3, 14.4))] }))
    }
    let asked = Asked::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    // It knows nothing of the rest, like the service in most of the world.
    let app = Router::new()
        .route("/locationforecast/2.0/complete", get(answer))
        .route("/metalerts/2.0/current.json", get(warnings))
        .with_state(asked.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (address, asked)
}

fn forecasts(asked: &Asked) -> Vec<(String, String)> {
    asked.lock().unwrap().iter().filter(|(path, _)| path.starts_with("/locationforecast")).cloned().collect()
}

async fn add(session: &Session, name: &str, options: serde_json::Value) -> uuid::Uuid {
    let content = CalendarContent::Provided { by: "weather".into(), options };
    let details = json!({ "audience": "private", "name": name, "color": "#3F7AE0", "content": content });
    session.add_calendar(&serde_json::from_value(details).unwrap()).await.unwrap().id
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
        let asked = forecasts(&asked);
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "/locationforecast/2.0/complete?lat=59.91&lon=10.75");
        assert!(asked[0].1.starts_with("home-weather/") && !asked[0].1.contains('@'));
    }

    // A moment later come the warnings, and nobody hears where the home is for those.
    let mut warnings = vec![];
    for _ in 0..100 {
        warnings = emil.forecast(None).await.unwrap().unwrap().more.warnings;
        if !warnings.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(warnings.iter().map(|warning| warning.id.as_str()).collect::<Vec<_>>(), ["oslo"]);
    let alerts = |(path, _): &&(String, String)| path.starts_with("/metalerts");
    assert_eq!(asked.lock().unwrap().iter().find(alerts).unwrap().0, "/metalerts/2.0/current.json?lang=en");
    let noticed = emil.notices().await.unwrap();
    assert!(noticed.iter().any(|notice| notice.title == "Orange warning: Heavy snow"), "{noticed:?}");

    // Another place has clocks of its own.
    let canaries = emil.forecast(Some((28.1, -15.4))).await.unwrap().unwrap();
    assert_eq!(canaries.time_zone, "Atlantic/Canary");
    assert_eq!(emil.forecast(Some((99.0, 0.0))).await.map_err(refusal).unwrap_err(), ProblemCode::BadRequest);

    // Calendars for both places. The one for the holiday only shows the days of it.
    let today = forecast.hours[1].from.in_tz("Europe/Oslo").unwrap().date();
    let place = json!({ "address": "Las Palmas", "latitude": 28.1, "longitude": -15.4, "country": "ES" });
    let holiday = add(&emil, "Las Palmas", json!({ "place": place, "until": today, "sun": true })).await;
    let at_home = add(&emil, "Weather", json!({})).await;
    let request = |calendar| AgendaRequest {
        from: today,
        to: today.saturating_add(20.days()),
        time_zone: "Europe/Oslo".into(),
        calendars: vec![calendar],
    };
    let shown = emil.agenda(&request(holiday)).await.unwrap().occurrences;
    let titles: Vec<_> = shown.iter().map(|shown| (shown.icon.as_deref().unwrap(), shown.look.clone())).collect();
    assert_eq!(titles.len(), 2, "{shown:?}");
    assert!(titles.contains(&("🌨", Look::Mark)) && titles.contains(&("🌅", Look::Mark)));
    let shown = emil.agenda(&request(at_home)).await.unwrap();
    assert!((2..=4).contains(&shown.occurrences.len()) && shown.problems.is_empty());
    assert_eq!(shown.occurrences[0].title, "−3° / −3°");
    assert!(shown.occurrences[0].location.starts_with("Snow, "), "{}", shown.occurrences[0].location);
    assert_eq!(forecasts(&asked).len(), 2);
    emil.allow_weather(false).await.unwrap();
    let told = emil.agenda(&request(at_home)).await.unwrap().problems.remove(0).reason;
    assert!(told.contains("turn"), "{told}");
    emil.allow_weather(true).await.unwrap();

    // What is known survives a restart.
    let hub = hub.restart().await;
    assert_eq!(emil.forecast(None).await.unwrap().unwrap().made_at, forecast.made_at);
    assert_eq!(forecasts(&asked).len(), 2);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn the_night_sky_has_a_calendar_without_asking_anybody() {
    let (address, asked) = pretend_yr().await;
    let hub = TestHub::start_with(|config| config.weather_service = Some(address)).await;
    let emil = owner(&hub).await;
    let sky =
        emil.calendars().await.unwrap().into_iter().find(|calendar| calendar.details.name == "Night sky").unwrap();
    let request = AgendaRequest {
        from: "2027-01-01".parse().unwrap(),
        to: "2027-12-31".parse().unwrap(),
        time_zone: "Europe/Oslo".into(),
        calendars: vec![sky.id],
    };
    let without_home = emil.agenda(&request).await.unwrap();
    assert!(without_home.occurrences.is_empty() && without_home.problems[0].reason.contains("location isn't set"));

    let home = Location { address: "Storgata 12".into(), latitude: 59.913_9, longitude: 10.752_2, country: None };
    emil.set_location(&home).await.unwrap();
    let shown = emil.agenda(&request).await.unwrap();
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    let find = |title: &str| shown.occurrences.iter().find(|shown| shown.title == title).expect(title);
    let eclipse = find("Partial solar eclipse");
    assert_eq!((eclipse.location.as_str(), &eclipse.look), ("Halfway up in the south-east around 11:13", &Look::Event));
    assert!(eclipse.notes.contains("14%") && eclipse.sky.is_some() && !eclipse.busy);
    assert_eq!(find("Jupiter at its brightest").look, Look::Mark);
    assert!(find("Winter solstice").moment.is_some() && find("Winter solstice").sky.is_none());
    assert!(asked.lock().unwrap().is_empty());
    hub.running.stop().await.unwrap();
}
