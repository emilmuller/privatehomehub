//! Signing in to an account on a page of the service, as Google wants it. Behind the page is the calendar of a second
//! hub.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Redirect, Response},
    routing::{any, get, post},
};
use common::{TestHub, family, owner, refusal};
use data_encoding::{BASE64, BASE64URL_NOPAD};
use hub_client::{
    Error, PageSignIn, Session, SignInFor,
    protocol::{
        Audience, ProblemCode,
        accounts::{Registration, SignIn},
        apps::{Access, Allowed},
        calendar::*,
    },
};
use jiff::civil::date;
use serde_json::{Value, json};

const EMAIL: &str = "emil@gmail.example";

/// What the other side knows.
#[derive(Default)]
struct Books {
    /// Where its calendars really are, and what opens them.
    behind: (String, String),
    challenge: String,
    /// What opens the calendars from outside. Another one is given out every time, and the ones before go on.
    access: Vec<String>,
    grants: Vec<String>,
    has_ended: bool,
    unticked: bool,
    given_back: Vec<String>,
}

type Google = Arc<Mutex<Books>>;

/// The page. Whoever opens it says yes right away.
async fn page(State(google): State<Google>, Query(asked): Query<HashMap<String, String>>) -> Redirect {
    assert_eq!(asked["client_id"], "our-hub");
    assert_eq!((&*asked["response_type"], &*asked["code_challenge_method"]), ("code", "S256"));
    assert_eq!(asked["prompt"], "select_account");
    google.lock().unwrap().challenge = asked["code_challenge"].clone();
    Redirect::to(&format!("{}/?state={}&code=yes", asked["redirect_uri"], asked["state"]))
}

async fn token(State(google): State<Google>, body: String) -> Response {
    let asked: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    let mut google = google.lock().unwrap();
    google.grants.push(asked["grant_type"].clone());
    assert_eq!((&*asked["client_id"], &*asked["client_secret"]), ("our-hub", "not-much-of-one"));
    let is_right = match &*asked["grant_type"] {
        "authorization_code" => {
            let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, asked["code_verifier"].as_bytes());
            asked["code"] == "yes" && BASE64URL_NOPAD.encode(digest.as_ref()) == google.challenge
        }
        "refresh_token" => asked["refresh_token"] == "for later" && !google.has_ended,
        _ => false,
    };
    if !is_right {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response();
    }
    let access = format!("key-{}", google.grants.len());
    google.access.push(access.clone());
    let calendar = if google.unticked { "" } else { " https://www.googleapis.com/auth/calendar" };
    let claims = BASE64URL_NOPAD.encode(json!({ "email": EMAIL, "aud": "our-hub" }).to_string().as_bytes());
    let mut answer = json!({
        "access_token": access,
        "expires_in": 3600,
        "token_type": "Bearer",
        "scope": format!("openid https://www.googleapis.com/auth/userinfo.email{calendar}"),
        "id_token": format!("e30.{claims}.c2lnbmVk"),
    });
    if asked["grant_type"] == "authorization_code" {
        answer["refresh_token"] = Value::from("for later");
    }
    Json(answer).into_response()
}

async fn revoke(State(google): State<Google>, body: String) {
    google.lock().unwrap().given_back.push(body);
}

async fn principal(Path(email): Path<String>) -> Redirect {
    assert_eq!(email, EMAIL);
    Redirect::temporary("/")
}

/// Everything else is the calendar.
async fn calendar(State(google): State<Google>, request: Request) -> Response {
    let ((behind, key), access) = {
        let google = google.lock().unwrap();
        (google.behind.clone(), google.access.clone())
    };
    let (parts, body) = request.into_parts();
    let shown = parts.headers.get(AUTHORIZATION).and_then(|key| key.to_str().ok()?.strip_prefix("Bearer "));
    if !shown.is_some_and(|shown| access.iter().any(|access| access == shown)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let http = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let mut headers = parts.headers;
    headers.insert(AUTHORIZATION, key.parse().unwrap());
    headers.remove("host");
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let sent = http.request(parts.method, format!("{behind}{}", parts.uri)).headers(headers).body(body);
    let answer = sent.send().await.unwrap();
    let mut response = Response::new(Body::empty());
    *response.status_mut() = answer.status();
    *response.headers_mut() = answer.headers().clone();
    response.headers_mut().remove("transfer-encoding");
    *response.body_mut() = Body::from(answer.bytes().await.unwrap());
    response
}

/// A Google with the calendar of somebody in it.
async fn google() -> (Google, String, TestHub, Session, uuid::Uuid) {
    let hub = TestHub::start().await;
    let there = owner(&hub).await;
    let details = CalendarDetails {
        name: "Work".into(),
        description: String::new(),
        color: "#2F9E8F".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    let work = there.add_calendar(&NewCalendar { audience: Audience::Private, details }).await.unwrap().id;
    let allowed = Allowed { areas: [("calendar".to_owned(), Access::Write)].into(), private: true };
    let key = there.connect_app("Google", allowed).await.unwrap();
    let google = Google::default();
    let basic = format!("Basic {}", BASE64.encode(format!("{}:{}", key.username, key.password).as_bytes()));
    google.lock().unwrap().behind = (format!("http://{}", hub.running.apps_address), basic);
    let router = Router::new()
        .route("/o/oauth2/v2/auth", get(page))
        .route("/token", post(token))
        .route("/revoke", post(revoke))
        .route("/caldav/v2/{email}/user", any(principal))
        .fallback(calendar)
        .with_state(google.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (google, address, hub, there, work)
}

/// What a person does: the app opens a page, and they say yes there.
async fn sign_in(session: &Session) -> Result<AccountCalendars, Error> {
    let page = PageSignIn::begin(session, SignInFor::Calendars, "google", Some(EMAIL.into())).await?;
    let browser = reqwest::Client::builder().no_proxy().build().unwrap();
    let address = page.address().to_owned();
    let visit = tokio::spawn(async move { browser.get(address).send().await.unwrap().text().await.unwrap() });
    let answer = page.answer().await.unwrap();
    assert!(visit.await.unwrap().contains("go back to Private Home Hub"));
    session.finish_calendar_sign_in(&answer).await
}

fn event(calendar: uuid::Uuid, title: &str, day: i8) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Days { first: date(2027, 5, day), last: date(2027, 5, day) },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        about: vec![],
        meeting: None,
    }
}

async fn has(session: &Session, calendar: uuid::Uuid, title: &str) {
    for _ in 0..200 {
        let found = session.search_events(title).await.unwrap();
        if found.iter().any(|event| event.details.calendar == calendar) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{title} never got there");
}

fn words(error: Error) -> String {
    match error {
        Error::Refused(problem) => problem.title,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn signs_in_on_the_page_of_the_service() {
    let (google, address, _behind, there, work) = google().await;
    let hub = TestHub::start_with(|config| config.sign_in_service = Some(address)).await;
    let (emil, anna) = family(&hub).await;

    // Only a link, until the owner has made the hub known there.
    let service = async || {
        let services = emil.calendar_services().await.unwrap();
        services.into_iter().find(|service| service.id == "google").unwrap()
    };
    assert!(matches!(service().await.sign_in, SignIn::OnlyLink { .. }) && !service().await.setup.unwrap().is_done);
    assert!(sign_in(&emil).await.is_err());
    let registration = Registration { id: "our-hub".into(), secret: Some("not-much-of-one".into()) };
    assert_eq!(refusal(anna.register_service("google", &registration).await.unwrap_err()), ProblemCode::NotAllowed);
    emil.register_service("google", &registration).await.unwrap();
    assert!(matches!(service().await.sign_in, SignIn::Page { .. }));

    // Who does not let the hub see the calendar is told so.
    google.lock().unwrap().unticked = true;
    assert!(words(sign_in(&anna).await.unwrap_err()).contains("keep the calendar permission selected"));
    google.lock().unwrap().unticked = false;

    let found = sign_in(&anna).await.unwrap();
    assert_eq!(found.account.username, EMAIL);
    let outside = found.calendars.iter().find(|calendar| calendar.name == "Work").unwrap();
    let wanted = ConnectCalendars { audience: Audience::Private, addresses: vec![outside.address.clone()] };
    there.add_event(&event(work, "Planning", 4)).await.unwrap();
    let here = anna.connect_calendars(found.account.id, &wanted).await.unwrap()[0].id;
    has(&anna, here, "Planning").await;
    assert!(emil.calendar_accounts().await.unwrap().is_empty());

    // The key ends early, and the hub gets another one without anybody noticing.
    google.lock().unwrap().access.clear();
    let before = google.lock().unwrap().grants.len();
    anna.add_event(&event(here, "Party", 20)).await.unwrap();
    has(&there, work, "Party").await;
    assert_eq!(google.lock().unwrap().grants[before..], ["refresh_token"]);

    // Somebody takes the hub's access away there. It says so, and signing in again repairs it.
    {
        let mut google = google.lock().unwrap();
        google.has_ended = true;
        google.access.clear();
    }
    anna.add_event(&event(here, "Later", 21)).await.unwrap();
    let mut problem = None;
    for _ in 0..100 {
        problem = anna.calendar_accounts().await.unwrap()[0].problem.clone();
        if problem.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(problem.unwrap().contains("again"));
    google.lock().unwrap().has_ended = false;
    let again = sign_in(&anna).await.unwrap();
    assert_eq!(again.account.id, found.account.id);
    has(&there, work, "Later").await;

    anna.remove_calendar_account(found.account.id).await.unwrap();
    assert_eq!(google.lock().unwrap().given_back, ["token=for+later&token_type_hint=refresh_token"]);
}
