//! Apps that somebody else made, from the first request to being disconnected.

mod common;

use aws_lc_rs::digest;
use axum::{Json, Router, routing::get};
use common::{TestHub, family, refusal};
use data_encoding::BASE64URL_NOPAD;
use hub_client::{
    Session,
    protocol::{
        ProblemCode,
        apps::{Access, Allowed},
        calendar::{Audience, EventDetails, NewCalendar, When},
    },
};
use reqwest::{Client, StatusCode, Url, header::WWW_AUTHENTICATE, redirect::Policy};
use serde_json::{Value, json};

fn calendars(private: bool) -> Allowed {
    Allowed { areas: [("calendar".to_owned(), Access::Read)].into(), private }
}

fn http() -> Client {
    Client::builder().redirect(Policy::none()).no_proxy().build().unwrap()
}

fn door(hub: &TestHub) -> String {
    format!("http://{}", hub.running.apps_address)
}

/// A calendar with one event of the same name.
async fn calendar(session: &Session, name: &str, audience: Audience) {
    let details = serde_json::from_value(json!({ "name": name, "color": "#3F7AE0" })).unwrap();
    let calendar = session.add_calendar(&NewCalendar { audience, details }).await.unwrap();
    let day = "2027-01-05".parse().unwrap();
    let event: EventDetails = serde_json::from_value(json!({
        "calendar": calendar.id, "title": name, "when": When::Days { first: day, last: day }
    }))
    .unwrap();
    session.add_event(&event).await.unwrap();
}

#[tokio::test]
async fn a_calendar_program_sees_what_its_person_allowed() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    calendar(&emil, "Dinner with everybody", Audience::Family).await;
    calendar(&emil, "Present for Anna", Audience::OnlyMe).await;
    calendar(&anna, "Present for Emil", Audience::OnlyMe).await;
    let (http, feed) = (http(), format!("{}/calendar.ics", door(&hub)));

    let shared = emil.connect_app("Thunderbird", calendars(false)).await.unwrap();
    let open = |username: &str, password: &str| http.get(&feed).basic_auth(username, Some(password)).send();
    let text = open(&shared.username, &shared.password).await.unwrap().text().await.unwrap();
    assert!(text.contains("Dinner with everybody") && !text.contains("Present"), "{text}");

    // Allowing more works at once, and never opens what belongs to somebody else.
    emil.change_app(shared.app.id, &calendars(true)).await.unwrap();
    let text = open("Emil", &shared.password.to_uppercase()).await.unwrap().text().await.unwrap();
    assert!(text.contains("Present for Anna") && !text.contains("Present for Emil"), "{text}");
    assert_eq!(http.get(&feed).bearer_auth(&shared.password).send().await.unwrap().status(), StatusCode::OK);

    for (username, password) in [("anna", shared.password.as_str()), ("emil", "correct horse"), ("emil", "")] {
        assert_eq!(open(username, password).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }
    let nobody = http.get(&feed).send().await.unwrap();
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);
    let ways: Vec<_> = nobody.headers().get_all(WWW_AUTHENTICATE).iter().map(|way| way.to_str().unwrap()).collect();
    assert!(ways[0].starts_with("Bearer resource_metadata=") && ways[1].starts_with("Basic "), "{ways:?}");

    // The door for other apps leads nowhere else, and the one for our apps does not take their passwords.
    let ours = http.get(format!("{}/v1/me", door(&hub))).basic_auth("emil", Some(&shared.password)).send().await;
    assert_eq!(ours.unwrap().status(), StatusCode::NOT_FOUND);
    let page = http.get(&feed).basic_auth("emil", Some(&shared.password));
    assert_eq!(page.header("origin", "https://evil.example").send().await.unwrap().status(), StatusCode::FORBIDDEN);
    let renamed = http.get(&feed).header("host", "evil.example").send().await.unwrap();
    assert_eq!(renamed.status(), StatusCode::MISDIRECTED_REQUEST);

    assert_eq!(refusal(anna.disconnect_app(shared.app.id).await.unwrap_err()), ProblemCode::NotFound);
    assert!(anna.connected_apps().await.unwrap().apps.is_empty());
    let mine = emil.connected_apps().await.unwrap().apps;
    assert!(mine[0].last_used_at.is_some() && mine[0].website.is_none());
    emil.disconnect_app(shared.app.id).await.unwrap();
    assert_eq!(open("emil", &shared.password).await.unwrap().status(), StatusCode::UNAUTHORIZED);

    let unknown = Allowed { areas: [("everything".to_owned(), Access::Write)].into(), private: true };
    assert_eq!(refusal(emil.connect_app("Odd", unknown).await.unwrap_err()), ProblemCode::BadRequest);
}

/// An app that signs in with OAuth, with a website that describes it.
struct OutsideClient {
    http: Client,
    id: String,
    door: String,
}

const VERIFIER: &str = "a-secret-that-only-the-app-knows-and-nobody-else";
const BACK: &str = "http://127.0.0.1:5123/callback";

impl OutsideClient {
    async fn new(hub: &TestHub) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let id = format!("http://{}/client.json", listener.local_addr().unwrap());
        let description = json!({
            "client_id": id, "client_name": "Helper <b>", "redirect_uris": ["http://127.0.0.1/callback"],
            "token_endpoint_auth_method": "none"
        });
        let site = Router::new().route("/client.json", get(async move || Json(description)));
        tokio::spawn(async move { axum::serve(listener, site).await });
        Self { http: http(), id, door: door(hub) }
    }

    async fn ask(&self, change: &[(&str, &str)]) -> reqwest::Response {
        let challenge = BASE64URL_NOPAD.encode(digest::digest(&digest::SHA256, VERIFIER.as_bytes()).as_ref());
        let resource = format!("{}/calendar.ics", self.door);
        let mut query = vec![
            ("response_type", "code"),
            ("client_id", &self.id),
            ("redirect_uri", BACK),
            ("state", "xyz"),
            ("scope", "calendar:read something:else"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("resource", &resource),
        ];
        for (name, value) in change {
            query.iter_mut().find(|(known, _)| known == name).unwrap().1 = value;
        }
        self.http.get(format!("{}/oauth/authorize", self.door)).query(&query).send().await.unwrap()
    }

    /// Opens the page. Returns the code on it and the address the page watches.
    async fn page(&self) -> (String, String) {
        let page = self.ask(&[]).await;
        assert_eq!(page.status(), StatusCode::OK);
        let page = page.text().await.unwrap();
        assert!(page.contains("Helper &lt;b&gt;") && !page.contains("Helper <b>"));
        let between = |from: &str, to: &str| page.split_once(from).unwrap().1.split_once(to).unwrap().0.to_owned();
        (between("<output aria-label=\"", "\""), format!("{}/oauth/waiting/{}", self.door, between("waiting/", "'")))
    }

    async fn goes_on(&self, watch: &str) -> Option<Url> {
        let progress: Value = self.http.get(watch).send().await.unwrap().json().await.unwrap();
        progress["goes_on"].as_str().map(|address| address.parse().unwrap())
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<Value, String> {
        let request = self.http.post(format!("{}/oauth/token", self.door)).form(form);
        let reply = request.send().await.unwrap();
        let good = reply.status() == StatusCode::OK;
        let reply: Value = reply.json().await.unwrap();
        if good { Ok(reply) } else { Err(reply["error"].as_str().unwrap().into()) }
    }

    async fn exchange(&self, code: &str, verifier: &str) -> Result<Value, String> {
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", &self.id),
            ("code", code),
            ("redirect_uri", BACK),
            ("code_verifier", verifier),
        ];
        self.token(&form).await
    }

    async fn refresh(&self, token: &str) -> Result<Value, String> {
        self.token(&[("grant_type", "refresh_token"), ("client_id", &self.id), ("refresh_token", token)]).await
    }

    async fn feed(&self, token: &str) -> StatusCode {
        let request = self.http.get(format!("{}/calendar.ics", self.door)).bearer_auth(token);
        request.send().await.unwrap().status()
    }
}

fn part<'a>(url: &'a Url, name: &str) -> Option<std::borrow::Cow<'a, str>> {
    url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value)
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap().into()
}

#[tokio::test]
async fn an_app_asks_and_is_let_in_from_our_own_app() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let app = OutsideClient::new(&hub).await;

    // The app finds everything it needs from the address it wanted to use.
    let read = async |path: &str| -> Value {
        app.http.get(format!("{}{path}", app.door)).send().await.unwrap().json().await.unwrap()
    };
    let resource = read("/.well-known/oauth-protected-resource/calendar.ics").await;
    assert_eq!(resource["resource"], format!("{}/calendar.ics", app.door));
    assert_eq!(resource["authorization_servers"], json!([app.door]));
    let about = read("/.well-known/oauth-authorization-server").await;
    assert_eq!((&about["issuer"], &about["client_id_metadata_document_supported"]), (&json!(app.door), &json!(true)));

    // Whatever is wrong is noticed before anybody types a code.
    for wrong in [("redirect_uri", "https://evil.example/callback"), ("client_id", "unknown")] {
        assert_eq!(app.ask(&[wrong]).await.status(), StatusCode::BAD_REQUEST);
    }
    for wrong in [("code_challenge_method", "plain"), ("resource", "https://evil.example/"), ("response_type", "token")]
    {
        let refused = app.ask(&[wrong]).await;
        assert_eq!(refused.status(), StatusCode::FOUND);
        assert!(refused.headers()["location"].to_str().unwrap().starts_with(&format!("{BACK}?error=")));
    }

    let (code, watch) = app.page().await;
    assert!(app.goes_on(&watch).await.is_none());
    assert_eq!(refusal(emil.app_request("aaaa-aaaa").await.unwrap_err()), ProblemCode::NotFound);
    let request = emil.app_request(&code.to_uppercase().replace('-', " ")).await.unwrap();
    assert_eq!((request.name.as_str(), request.website.as_str()), ("Helper <b>", "127.0.0.1"));
    assert_eq!((request.goes_to, request.wants), (None, calendars(false)));
    emil.answer_app(&code, Some(calendars(false))).await.unwrap();
    assert_eq!(refusal(emil.answer_app(&code, None).await.unwrap_err()), ProblemCode::NotFound);

    let next = app.goes_on(&watch).await.unwrap();
    assert!(next.as_str().starts_with(BACK));
    assert_eq!((part(&next, "state").unwrap(), part(&next, "iss").unwrap()), ("xyz".into(), app.door.as_str().into()));
    let tokens = app.exchange(&part(&next, "code").unwrap(), VERIFIER).await.unwrap();
    assert_eq!(app.exchange(&part(&next, "code").unwrap(), VERIFIER).await.unwrap_err(), "invalid_grant");
    assert_eq!(tokens["scope"], "calendar:read");
    let (access, refresh) = (text(&tokens, "access_token"), text(&tokens, "refresh_token"));
    assert_eq!(app.feed(&access).await, StatusCode::OK);
    assert_eq!(app.feed(&refresh).await, StatusCode::UNAUTHORIZED);
    assert_eq!(emil.connected_apps().await.unwrap().apps[0].website.as_deref(), None, "only https ids have a website");

    // A lost answer is no problem, but an old token that turns up later means that somebody copied it.
    let second = text(&app.refresh(&refresh).await.unwrap(), "refresh_token");
    let third = app.refresh(&refresh).await.unwrap();
    assert_eq!(app.feed(&text(&third, "access_token")).await, StatusCode::OK);
    let mut vault = common::connect(&vault_role(&hub)).await;
    let later = "update app_secrets set replaced_at = replaced_at - interval '1 hour'";
    sqlx::query(later).execute(&mut vault).await.unwrap();
    assert_eq!(app.refresh(&refresh).await.unwrap_err(), "invalid_grant");
    assert_eq!(app.refresh(&second).await.unwrap_err(), "invalid_grant");
    assert_eq!(app.feed(&access).await, StatusCode::UNAUTHORIZED);
    assert!(emil.connected_apps().await.unwrap().apps.is_empty());

    // Saying no, and somebody who caught the authorization code on its way.
    let (code, watch) = app.page().await;
    emil.answer_app(&code, None).await.unwrap();
    assert_eq!(part(&app.goes_on(&watch).await.unwrap(), "error").unwrap(), "access_denied");
    let (code, watch) = app.page().await;
    emil.answer_app(&code, Some(calendars(false))).await.unwrap();
    let caught = app.goes_on(&watch).await.unwrap();
    assert_eq!(app.exchange(&part(&caught, "code").unwrap(), "a guess").await.unwrap_err(), "invalid_grant");
}

/// The database of accounts, which only the server opens otherwise.
fn vault_role(hub: &TestHub) -> sqlx::postgres::PgConnectOptions {
    let password = std::fs::read_to_string(hub.folder.path().join("secrets/database-vault")).unwrap();
    common::ai_role(hub.folder.path()).username("hub_vault").password(&password).database("vault")
}

/// A calendar program that speaks CalDAV.
struct Program {
    http: Client,
    door: String,
    username: String,
    password: String,
}

impl Program {
    async fn ask(
        &self,
        method: &str,
        path: &str,
        headers: &[(&'static str, &str)],
        body: &str,
    ) -> (StatusCode, String) {
        let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut request = self.http.request(method, format!("{}{path}", self.door)).body(body.to_owned());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let reply = request.basic_auth(&self.username, Some(&self.password)).send().await.unwrap();
        (reply.status(), reply.text().await.unwrap())
    }

    /// The tag of an event.
    async fn tag(&self, path: &str) -> String {
        let (status, text) = self.ask("PROPFIND", path, &[("depth", "0")], "").await;
        assert_eq!(status, StatusCode::MULTI_STATUS, "{text}");
        between(&text, "<d:getetag>", "</d:getetag>").replace("&quot;", "\"")
    }
}

fn between(text: &str, from: &str, to: &str) -> String {
    text.split_once(from).unwrap().1.split_once(to).unwrap().0.to_owned()
}

fn event_file(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{}\r\nEND:VCALENDAR\r\n", lines.trim())
}

#[tokio::test]
async fn a_calendar_program_changes_what_its_person_allowed() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    calendar(&emil, "Dinner with everybody", Audience::Family).await;
    calendar(&emil, "Present for Anna", Audience::OnlyMe).await;
    let made = emil.connect_app("Thunderbird", calendars(false)).await.unwrap();
    let program = Program { http: http(), door: door(&hub), username: made.username, password: made.password };

    // It finds the calendars from the name of the server alone.
    let nowhere = program.http.get(format!("{}/.well-known/caldav", program.door)).send().await.unwrap();
    assert_eq!(
        (nowhere.status(), nowhere.headers()["location"].as_bytes()),
        (StatusCode::MOVED_PERMANENTLY, &b"/calendars/"[..])
    );
    let (_, home) = program.ask("PROPFIND", "/calendars/", &[("depth", "1")], "").await;
    assert!(
        home.contains("Dinner with everybody") && home.contains("Birthdays") && !home.contains("Present"),
        "{home}"
    );
    let shown = emil.calendars().await.unwrap();
    let id = |name: &str| shown.iter().find(|calendar| calendar.details.name == name).unwrap().id;
    let shared = format!("/calendars/{}", id("Dinner with everybody"));
    let hidden = format!("/calendars/{}/", id("Present for Anna"));
    assert_eq!(program.ask("PROPFIND", &hidden, &[], "").await.0, StatusCode::NOT_FOUND);

    // Looking does not mean changing.
    let swim = |time: &str, more: &str| {
        event_file(&format!(
            "BEGIN:VEVENT\r\nUID:swim@test\r\nDTSTART;TZID=Europe/Copenhagen:20270105T{time}\r\nDURATION:PT1H\r\n\
             RRULE:FREQ=WEEKLY\r\nSUMMARY:Swimming\r\nEND:VEVENT\r\n{more}"
        ))
    };
    let path = format!("{shared}/swim%20one.ics");
    let write = async |file: &str, headers: &[(&'static str, &str)]| program.ask("PUT", &path, headers, file).await.0;
    assert_eq!(write(&swim("160000", ""), &[]).await, StatusCode::FORBIDDEN);
    let all = |access| Allowed { areas: [("calendar".to_owned(), access)].into(), private: false };
    emil.change_app(made.app.id, &all(Access::Write)).await.unwrap();
    assert_eq!(write(&swim("160000", ""), &[("if-none-match", "*")]).await, StatusCode::CREATED);
    assert_eq!(write(&swim("160000", ""), &[("if-none-match", "*")]).await, StatusCode::PRECONDITION_FAILED);
    let elsewhere = format!("{hidden}sneaky.ics");
    assert_eq!(program.ask("PUT", &elsewhere, &[], &swim("160000", "")).await.0, StatusCode::NOT_FOUND);

    // Everybody else sees it, and what they add stays when the program changes something else.
    let found = async || anna.search_events("Swimming").await.unwrap();
    let mut event = found().await.pop().unwrap();
    event.details.color = Some("#E04F5F".into());
    let edit = json!({ "version": event.version, "scope": "all", "details": event.details });
    let old = program.tag(&path).await;
    anna.change_event(event.id, &serde_json::from_value(edit).unwrap()).await.unwrap();
    assert_eq!(write(&swim("170000", ""), &[("if-match", &old)]).await, StatusCode::PRECONDITION_FAILED);
    let moved = "BEGIN:VEVENT\r\nUID:swim@test\r\nRECURRENCE-ID;TZID=Europe/Copenhagen:20270112T170000\r\n\
        DTSTART;TZID=Europe/Copenhagen:20270112T190000\r\nDURATION:PT1H\r\nSUMMARY:Swimming gala\r\nEND:VEVENT";
    let now = program.tag(&path).await;
    assert_eq!(write(&swim("170000", moved), &[("if-match", &now)]).await, StatusCode::NO_CONTENT);
    let events = found().await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(events.iter().all(|event| event.details.color.as_deref() == Some("#E04F5F")), "{events:?}");
    assert!(events.iter().any(|one| one.id == event.id) && events.iter().any(|one| one.series.is_some()));

    // It asks for a time, and for files by their address.
    let query = |from: &str, to: &str| {
        format!(
            "<c:calendar-query xmlns=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><prop><getetag/>\
             <c:calendar-data/></prop><c:filter><c:comp-filter name=\"VCALENDAR\"><c:comp-filter name=\"VEVENT\">\
             <c:time-range start=\"{from}\" end=\"{to}\"/></c:comp-filter></c:comp-filter></c:filter>\
             </c:calendar-query>"
        )
    };
    let (_, that_day) =
        program.ask("REPORT", &format!("{shared}/"), &[], &query("20270202T000000Z", "20270203T000000Z")).await;
    assert!(that_day.contains("Swimming gala") && that_day.contains("BEGIN:VTIMEZONE"), "{that_day}");
    assert!(!that_day.contains("SUMMARY:Dinner"));
    let (_, day_after) =
        program.ask("REPORT", &format!("{shared}/"), &[], &query("20270203T000000Z", "20270204T000000Z")).await;
    assert!(!day_after.contains("Swimming"), "{day_after}");
    let these = format!(
        "<c:calendar-multiget xmlns=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><prop><c:calendar-data/></prop>\
         <href>{path}</href><href>{shared}/gone.ics</href></c:calendar-multiget>"
    );
    let (_, these) = program.ask("REPORT", &format!("{shared}/"), &[], &these).await;
    assert!(these.contains("Swimming gala") && these.contains("404 Not Found"), "{these}");

    // Taking it back out of the series, then all of it.
    assert_eq!(write(&swim("170000", ""), &[]).await, StatusCode::NO_CONTENT);
    assert_eq!(found().await.len(), 1);
    assert_eq!(write("BEGIN:VCALENDAR\r\nEND:VCALENDAR", &[]).await, StatusCode::FORBIDDEN);
    let (status, _) = program.ask("DELETE", &path, &[("if-match", &program.tag(&path).await)], "").await;
    assert_eq!((status, found().await.len()), (StatusCode::NO_CONTENT, 0));
    assert_eq!(program.ask("DELETE", &format!("{shared}/"), &[], "").await.0, StatusCode::FORBIDDEN);
}

/// Programs do not know what a full moon is. They get dates, and sending those back changes nothing.
#[tokio::test]
async fn days_without_a_pattern_survive_other_programs() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let made =
        emil.connect_app("DAVx5", Allowed { areas: [("calendar".to_owned(), Access::Write)].into(), private: true });
    let made = made.await.unwrap();
    let program = Program { http: http(), door: door(&hub), username: made.username, password: made.password };
    let calendar = emil.calendars().await.unwrap().into_iter().find(|one| one.details.name == "Personal").unwrap();
    let details = json!({
        "calendar": calendar.id, "title": "Walk", "repeat": {"type": "days", "days": {"anchor": {"type": "moon", "phase": "full"}}},
        "when": {"type": "times", "start": "2027-01-22T19:00:00", "end": "2027-01-22T20:00:00", "time_zone": "Europe/Copenhagen"},
    });
    let event = emil.add_event(&serde_json::from_value(details).unwrap()).await.unwrap();
    let path = format!("/calendars/{}/{}.ics", calendar.id, event.id);
    let (_, file) = program.ask("GET", &path, &[], "").await;
    let without_ours: Vec<_> =
        file.replace("\r\n ", "").split("\r\n").filter(|line| !line.starts_with("X-")).map(str::to_owned).collect();
    let file = without_ours.join("\r\n").replace("SUMMARY:Walk", "SUMMARY:Long walk");
    assert!(file.contains("RDATE") && !file.contains("PRIVATEHOMEHUB"), "{file}");
    assert_eq!(program.ask("PUT", &path, &[], &file).await.0, StatusCode::NO_CONTENT);
    let events = emil.search_events("walk").await.unwrap();
    assert_eq!((events.len(), events[0].details.title.as_str()), (1, "Long walk"));
    assert_eq!((events[0].id, &events[0].details.repeat), (event.id, &event.details.repeat));
}
