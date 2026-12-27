//! One sign-in for the mail and the calendars of an account, with a password or on a page of the service as Google wants
//! it. The mail is made up, and behind the calendars is a second hub.

mod common;

use std::{collections::HashMap, sync::Arc, time::Duration};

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
    Error, PageSignIn, Session,
    protocol::{
        Audience, ProblemCode,
        accounts::{Helps, NewAccount, OpenedAccount, Part, PartState, Places, Registration, SignIn},
        apps::{Access, Allowed},
        calendar::*,
    },
};
use hub_pretend_mail::{PretendMail, Skills};
use jiff::civil::date;
use parking_lot::Mutex;
use serde_json::{Value, json};
use uuid::Uuid;

const EMAIL: &str = "emil@gmail.example";
const PASSWORD: &str = "abcd efgh";

/// What the other side knows.
struct Books {
    mail: PretendMail,
    /// Where its calendars really are, and what opens them.
    behind: (String, String),
    challenge: String,
    /// What opens the calendars from outside. Another one is given out every time, and the ones before go on.
    access: Vec<String>,
    grants: Vec<String>,
    has_ended: bool,
    /// Whether the calendar takes none of the keys that are given out.
    is_closed: bool,
    /// What somebody leaves selected on the page.
    allows: &'static str,
    given_back: Vec<String>,
}

type Google = Arc<Mutex<Books>>;

/// The page. Whoever opens it says yes right away.
async fn page(State(google): State<Google>, Query(asked): Query<HashMap<String, String>>) -> Redirect {
    assert_eq!(asked["client_id"], "our-hub");
    assert_eq!((&*asked["response_type"], &*asked["code_challenge_method"]), ("code", "S256"));
    google.lock().challenge = asked["code_challenge"].clone();
    Redirect::to(&format!("{}/?state={}&code=yes", asked["redirect_uri"], asked["state"]))
}

async fn token(State(google): State<Google>, body: String) -> Response {
    let asked: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    let mut google = google.lock();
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
    if !google.is_closed {
        google.access.push(access.clone());
    }
    google.mail.set_password(EMAIL, &access);
    let claims = BASE64URL_NOPAD.encode(json!({ "email": EMAIL, "aud": "our-hub" }).to_string().as_bytes());
    let mut answer = json!({
        "access_token": access,
        "expires_in": 3600,
        "token_type": "Bearer",
        "scope": google.allows,
        "id_token": format!("e30.{claims}.c2lnbmVk"),
    });
    if asked["grant_type"] == "authorization_code" {
        answer["refresh_token"] = Value::from("for later");
    }
    Json(answer).into_response()
}

async fn revoke(State(google): State<Google>, body: String) {
    google.lock().given_back.push(body);
}

async fn principal(Path(email): Path<String>) -> Redirect {
    assert_eq!(email, EMAIL);
    Redirect::temporary("/")
}

/// Everything else is the calendar. It takes a password too.
async fn calendar(State(google): State<Google>, request: Request) -> Response {
    let ((behind, key), access) = {
        let google = google.lock();
        (google.behind.clone(), google.access.clone())
    };
    let (parts, body) = request.into_parts();
    let shown = parts.headers.get(AUTHORIZATION).and_then(|key| key.to_str().ok()).unwrap_or_default();
    let password = format!("Basic {}", BASE64.encode(format!("{EMAIL}:{PASSWORD}").as_bytes()));
    if shown != password && !access.iter().any(|access| shown.strip_prefix("Bearer ") == Some(access)) {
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

const MAIL: &str = "https://mail.google.com/";
const CALENDARS: &str = "https://www.googleapis.com/auth/calendar";
const BOTH: &str = "openid https://mail.google.com/ https://www.googleapis.com/auth/calendar";

/// A Google with the mail and the calendar of somebody in it.
async fn google() -> (Google, String, TestHub, Session, Uuid) {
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
    let basic = format!("Basic {}", BASE64.encode(format!("{}:{}", key.username, key.password).as_bytes()));
    let mail = PretendMail::start(Skills::ALL).await.unwrap();
    mail.add_mailbox(EMAIL, PASSWORD);
    let google = Arc::new(Mutex::new(Books {
        mail,
        behind: (format!("http://{}", hub.running.apps_address), basic),
        challenge: String::new(),
        access: vec![],
        grants: vec![],
        has_ended: false,
        is_closed: false,
        allows: BOTH,
        given_back: vec![],
    }));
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

/// A hub that knows this Google.
async fn hub(google: &Google, address: String) -> TestHub {
    let mail = google.lock().mail.address().to_owned();
    TestHub::start_with(|config| {
        config.sign_in_service = Some(address);
        config.mail_service = Some(mail);
    })
    .await
}

/// What a person does: the app opens a page, and they say yes there.
async fn sign_in(session: &Session, parts: &[Part], account: Option<Uuid>) -> Result<OpenedAccount, Error> {
    let page = PageSignIn::begin(session, "google", parts.into(), Some(EMAIL.into()), account).await?;
    let browser = reqwest::Client::builder().no_proxy().build().unwrap();
    let address = page.address().to_owned();
    let visit = tokio::spawn(async move { browser.get(address).send().await.unwrap().text().await.unwrap() });
    let answer = page.answer().await.unwrap();
    assert!(visit.await.unwrap().contains("go back to Private Home Hub"));
    session.finish_sign_in(&answer).await
}

/// An account at a service that the hub does not know, with the calendars at this address.
fn with_password(address: &str, password: &str, parts: &[Part]) -> NewAccount {
    let places = Places { calendars: Some(address.into()), ..Places::default() };
    NewAccount { parts: parts.into(), places, ..NewAccount::mailbox(EMAIL, password) }
}

/// Connects the calendar with this name, and answers its id here.
async fn connect(session: &Session, account: Uuid, name: &str) -> Uuid {
    let there = session.calendars_in(account).await.unwrap().calendars;
    let address = there.into_iter().find(|calendar| calendar.name == name).unwrap().address;
    let wanted = ConnectCalendars { audience: Audience::Private, addresses: vec![address] };
    session.connect_calendars(account, &wanted).await.unwrap()[0].id
}

fn used(opened: &OpenedAccount) -> Vec<Part> {
    opened.account.uses.iter().map(|used| used.part).collect()
}

/// Waits until it is so.
async fn until<T>(what: &str, is_so: impl AsyncFn() -> Option<T>) -> T {
    for _ in 0..200 {
        if let Some(found) = is_so().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never: {what}");
}

/// Waits until a part of the only account is locked out, and answers why.
async fn locked_out(session: &Session, part: Part) -> String {
    until("the hub is locked out", async || match &session.accounts().await.unwrap()[0].used_for(part)?.state {
        PartState::SignIn { reason } => Some(reason.clone()),
        _ => None,
    })
    .await
}

fn event(calendar: Uuid, title: &str, day: i8) -> EventDetails {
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
        meeting: None,
    }
}

async fn has(session: &Session, calendar: Uuid, title: &str) {
    until(title, async || {
        let found = session.search_events(title).await.unwrap();
        found.iter().any(|event| event.details.calendar == calendar).then_some(())
    })
    .await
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
    let hub = hub(&google, address).await;
    let (emil, anna) = family(&hub).await;
    let calendars = [Part::Calendars];

    // Only with a password, until the owner has made the hub known there.
    let service = async || {
        let services = emil.account_services().await.unwrap();
        services.into_iter().find(|service| service.id == "google").unwrap()
    };
    assert!(matches!(service().await.sign_in, SignIn::Password { .. }) && !service().await.setup.unwrap().is_done);
    assert!(sign_in(&emil, &calendars, None).await.is_err());
    let registration = Registration { id: "our-hub".into(), secret: Some("not-much-of-one".into()) };
    assert_eq!(refusal(anna.register_service("google", &registration).await.unwrap_err()), ProblemCode::NotAllowed);
    emil.register_service("google", &registration).await.unwrap();
    assert!(matches!(service().await.sign_in, SignIn::Page { .. }));

    // Who does not let the hub see the calendar is told so.
    google.lock().allows = "openid";
    assert!(words(sign_in(&anna, &calendars, None).await.unwrap_err()).contains("keep this permission selected"));
    assert!(anna.accounts().await.unwrap().is_empty());

    google.lock().allows = CALENDARS;
    let found = sign_in(&anna, &calendars, None).await.unwrap();
    assert_eq!((found.account.username.as_str(), found.account.has_password), (EMAIL, false));
    let account = found.account.id;
    there.add_event(&event(work, "Planning", 4)).await.unwrap();
    let here = connect(&anna, account, "Work").await;
    has(&anna, here, "Planning").await;
    assert!(emil.accounts().await.unwrap().is_empty());

    // The key ends early, and the hub gets another one without anybody noticing.
    google.lock().access.clear();
    let before = google.lock().grants.len();
    anna.add_event(&event(here, "Party", 20)).await.unwrap();
    has(&there, work, "Party").await;
    assert_eq!(google.lock().grants[before..], ["refresh_token"]);

    // Somebody takes the hub's access away there. It says so, and signing in again repairs it.
    {
        let mut google = google.lock();
        google.has_ended = true;
        google.access.clear();
    }
    anna.add_event(&event(here, "Later", 21)).await.unwrap();
    assert!(locked_out(&anna, Part::Calendars).await.contains("again"));
    google.lock().has_ended = false;
    let again = sign_in(&anna, &calendars, Some(account)).await.unwrap();
    assert_eq!(again.account.id, account);
    has(&there, work, "Later").await;

    // The next key doesn't help either. Nobody has typed a password here, so none is wrong.
    {
        let mut google = google.lock();
        google.is_closed = true;
        google.access.clear();
    }
    anna.add_event(&event(here, "Even later", 22)).await.unwrap();
    assert!(locked_out(&anna, Part::Calendars).await.contains("again"));
    google.lock().is_closed = false;
    sign_in(&anna, &calendars, Some(account)).await.unwrap();
    has(&there, work, "Even later").await;

    // For the mail, Google has to say yes first. The page then asks for both.
    let refused = anna.turn_on(account, Part::Mail, Places::default()).await.unwrap();
    assert_eq!((used(&refused), refused.problems[0].helps), (vec![Part::Calendars], Helps::SignIn));
    google.lock().allows = MAIL;
    let less = words(sign_in(&anna, &[Part::Mail], Some(account)).await.unwrap_err());
    assert!(less.contains("no access to your calendars"), "{less}");
    google.lock().allows = BOTH;
    let both = sign_in(&anna, &[Part::Mail], Some(account)).await.unwrap();
    assert_eq!((both.account.id, used(&both)), (account, vec![Part::Mail, Part::Calendars]));
    assert!(both.problems.is_empty() && anna.mailboxes().await.unwrap()[0].id == account);
    has(&anna, here, "Planning").await;

    anna.remove_account_elsewhere(account).await.unwrap();
    assert_eq!(google.lock().given_back, ["token=for+later"]);
    assert!(anna.mailboxes().await.unwrap().is_empty());
    assert!(anna.calendars().await.unwrap().iter().all(|calendar| calendar.id != here));
}

#[tokio::test]
async fn one_password_opens_the_mail_and_the_calendars() {
    let (google, address, _behind, there, work) = google().await;
    let hub = hub(&google, address.clone()).await;
    let (emil, anna) = family(&hub).await;
    let both = [Part::Mail, Part::Calendars];
    there.add_event(&event(work, "Planning", 4)).await.unwrap();

    assert!(words(emil.open_account(&with_password(&address, "wrong", &both)).await.unwrap_err()).contains("password"));
    let opened = emil.open_account(&with_password(&address, PASSWORD, &both)).await.unwrap();
    assert_eq!((used(&opened), opened.problems.len()), (both.to_vec(), 0));
    let account = opened.account.id;
    assert_eq!(emil.find_service(EMAIL).await.unwrap().account, Some(account));
    let here = connect(&emil, account, "Work").await;
    has(&emil, here, "Planning").await;
    assert_eq!(emil.mailboxes().await.unwrap()[0].id, account);
    let calendars = emil.account(account).await.unwrap().used_for(Part::Calendars).unwrap().clone();
    assert_eq!(calendars.names, ["Work"]);

    // One of them goes and comes back without a password, and the other one stays.
    emil.turn_off(account, Part::Mail).await.unwrap();
    assert!(emil.mailboxes().await.unwrap().is_empty());
    has(&emil, here, "Planning").await;
    let again = emil.turn_on(account, Part::Mail, Places::default()).await.unwrap();
    assert_eq!((used(&again), again.problems.len()), (both.to_vec(), 0));
    assert_eq!(emil.mailboxes().await.unwrap()[0].id, account);

    // Nobody else at home has anything to do with it.
    assert!(anna.accounts().await.unwrap().is_empty());
    assert_eq!(anna.find_service(EMAIL).await.unwrap().account, None);
    for error in [
        anna.account(account).await.map(drop).unwrap_err(),
        anna.turn_off(account, Part::Mail).await.unwrap_err(),
        anna.turn_on(account, Part::Mail, Places::default()).await.map(drop).unwrap_err(),
        anna.remove_account_elsewhere(account).await.unwrap_err(),
        anna.calendars_in(account).await.map(drop).unwrap_err(),
    ] {
        assert_eq!(refusal(error), ProblemCode::NotFound);
    }

    // The mail does not take the password any more. The hub says so where the person looks first.
    google.lock().mail.set_password(EMAIL, "another one");
    let hub = hub.restart().await;
    locked_out(&emil, Part::Mail).await;
    let notices = emil.notices().await.unwrap();
    let notice = notices.iter().find(|notice| notice.kind.contains("sign-in")).unwrap();
    assert!(notice.title.contains(EMAIL) && notice.private);
    assert!(anna.notices().await.unwrap().iter().all(|notice| !notice.title.contains(EMAIL)));

    // The last thing goes, and with it the account.
    emil.turn_off(account, Part::Mail).await.unwrap();
    emil.turn_off(account, Part::Calendars).await.unwrap();
    assert!(emil.accounts().await.unwrap().is_empty());
    assert!(emil.calendars().await.unwrap().iter().all(|calendar| calendar.id != here));
    assert_eq!(there.search_events("Planning").await.unwrap().len(), 1, "nothing changes there");
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_password_can_be_good_for_one_of_them_only() {
    let (google, address, _behind, _there, _work) = google().await;
    let hub = hub(&google, address.clone()).await;
    let emil = owner(&hub).await;
    google.lock().mail.set_password(EMAIL, "only for mail");

    let mail = emil.open_account(&with_password(&address, "only for mail", &[Part::Mail, Part::Calendars])).await;
    let mail = mail.unwrap();
    assert_eq!(used(&mail), [Part::Mail]);
    assert_eq!((mail.problems[0].part, mail.problems[0].helps), (Part::Calendars, Helps::SignIn));

    // With the other password the hub gets into the rest, and keeps both.
    let calendars = emil.open_account(&with_password(&address, PASSWORD, &[Part::Calendars])).await.unwrap();
    assert_eq!(used(&calendars), [Part::Calendars]);
    assert_ne!(calendars.account.id, mail.account.id);
    assert_eq!(emil.accounts().await.unwrap().len(), 2);
    assert_eq!(emil.mailboxes().await.unwrap()[0].id, mail.account.id);
}
