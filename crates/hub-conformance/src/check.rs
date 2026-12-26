//! The rules, one after the other. Each says in its own words what a hub has to do.

use std::{collections::BTreeSet, time::Duration};

use anyhow::{Context, bail, ensure};
use axum::http::{Method, StatusCode};
use hub_bridge::Welcome;
use hub_protocol::{
    add_ons::ADD_ONS,
    homes::{ALBUMS, CALENDARS, FILES, HomeLink, PEOPLE, SCREENS},
    known::is_name,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    home::{Answer, Home},
    newer::{NEW, add},
};

/// A rule, and what is wrong with it if the hub does not follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub says: &'static str,
    pub problem: Option<String>,
}

/// What the specification has for each feature, as a request that a hub with this feature understands. If it is a list,
/// it has one even if there is nothing to see.
const REQUESTS: [(&str, &str, &str); 13] = [
    (PEOPLE, "GET", "/people"),
    ("chats", "GET", "/chats"),
    ("chats", "GET", "/chats/people"),
    ("calls", "GET", "/chats/calls"),
    ("guests", "GET", "/chats/guests"),
    (ALBUMS, "GET", "/albums"),
    (ALBUMS, "GET", "/lent/{id}"),
    (FILES, "GET", "/lent/{id}"),
    ("posts", "GET", "/posts"),
    (CALENDARS, "PROPFIND", "/calendars/{id}/"),
    (SCREENS, "POST", "/screens/{id}"),
    (ADD_ONS, "POST", "/add-ons"),
    (ADD_ONS, "POST", "/add-ons/requests"),
];

const LISTS: [&str; 7] = ["/shared", "/people", "/chats", "/chats/people", "/chats/calls", "/chats/guests", "/posts"];

/// Goes through all rules with a hub that has made this invitation. It is used up afterwards, and the hub has had a home
/// called “Conformance check” that has ended the connection again. This only fails if the hub cannot be reached.
pub async fn check(link: &HomeLink) -> anyhow::Result<Vec<Rule>> {
    let home = Home::new(link).await?;
    let mut rules = Vec::new();
    let mut rule = |says, found: anyhow::Result<()>| {
        let problem = found.err().map(|error| format!("{error:#}"));
        rules.push(Rule { says, problem });
    };

    let welcome = home.call().await?;
    rule("Lets a home in that comes with an invitation, and shows it nothing before", before(&home, welcome).await);
    let card = home.card().await;
    rule("Refuses an invitation that it has not made", wrong_invitation(&home, &card).await);
    let theirs = meet(&home, &link.secret, card.clone()).await;
    let features = theirs.as_ref().ok().map(features);
    rule("Answers an invitation with its own card, whatever else the card of the other home says", theirs.map(drop));
    // Everything else needs a connection.
    let Some(features) = features else { return Ok(rules) };
    rule("Lets nobody else in with an invitation that is used", other_home(link).await);
    home.stay();
    is_fine(home.post("/v1/ready", &Value::Null).await?)?;
    rule("Introduces itself again whenever it is asked", card_again(&home, card).await);
    rule("Announces features by names that nobody else can use for something else", names(&features));
    rule("Says status 501 to a request that it doesn't know", unknown(&home).await);
    rule("Knows the requests of all features that it announces", announced(&home, &features).await);
    rule("Sends every list as an object with “items”", lists(&home).await);
    rule("Listens to news even if it doesn't know some of the topics", news(&home).await);
    rule("Gives away nothing that wasn't shared, and says why in a form that hubs can read", not_shared(&home).await);
    rule("Refuses requests that make no sense, and goes on", senseless(&home).await);
    rule("Goes on if everything the other home answers makes no sense", madness(&home).await);
    rule("Forgets a home that ends the connection", goodbye(&home).await);
    home.close().await;
    Ok(rules)
}

fn is_fine(answer: Answer) -> anyhow::Result<()> {
    ensure!(answer.status.is_success(), "the answer has status {}", answer.status);
    Ok(())
}

/// A refusal says the same as its status in words that a program can compare.
fn is_refused(answer: &Answer) -> anyhow::Result<()> {
    ensure!(answer.status.is_client_error(), "the answer has status {} instead of 4xx", answer.status);
    let problem = answer.json();
    for field in ["code", "title"] {
        ensure!(problem[field].is_string(), "a refusal has no “{field}”: {problem}");
    }
    Ok(())
}

async fn before(home: &Home, welcome: Welcome) -> anyhow::Result<()> {
    ensure!(welcome == Welcome::Guest, "it says “{welcome:?}” to somebody with an invitation");
    for path in ["/v1/people", "/v1/shared", "/v1/chats", "/v1/posts"] {
        is_refused(&home.get(path).await?)?;
    }
    Ok(())
}

async fn wrong_invitation(home: &Home, card: &Value) -> anyhow::Result<()> {
    let answer = home.post("/v1/meet", &json!({ "secret": Uuid::new_v4(), "card": card })).await?;
    is_refused(&answer)?;
    let code = &answer.json()["code"];
    ensure!(code == "link_not_valid", "the code is {code} and not “link_not_valid”");
    Ok(())
}

async fn meet(home: &Home, secret: &str, card: Value) -> anyhow::Result<Value> {
    let mut meet = json!({ "secret": secret, "card": card });
    add(&mut meet, true);
    let answer = home.post("/v1/meet", &meet).await?;
    let card = answer.json();
    is_fine(answer)?;
    is_card(&card)?;
    Ok(card)
}

fn is_card(card: &Value) -> anyhow::Result<()> {
    ensure!(card["name"].as_str().is_some_and(|name| !name.trim().is_empty()), "the card has no name: {card}");
    ensure!(card["place"].is_object(), "the card says no place: {card}");
    ensure!(card["hub"]["software"]["name"].is_string(), "the card doesn't say which software it is: {card}");
    ensure!(card["hub"]["software"]["version"].is_string(), "the card says no version: {card}");
    ensure!(card["hub"]["features"].is_array(), "the card announces no features: {card}");
    Ok(())
}

fn features(card: &Value) -> Vec<String> {
    let all = card["hub"]["features"].as_array().into_iter().flatten();
    all.map(|feature| feature["name"].as_str().unwrap_or_default().to_owned()).collect()
}

async fn other_home(link: &HomeLink) -> anyhow::Result<()> {
    let other = Home::new(link).await?;
    // It is turned away right at the door if no other invitation is open.
    if other.call().await? != Welcome::Nobody {
        let card = other.card().await;
        is_refused(&other.post("/v1/meet", &json!({ "secret": link.secret, "card": card })).await?)?;
        is_refused(&other.get("/v1/people").await?)?;
    }
    other.close().await;
    Ok(())
}

async fn card_again(home: &Home, mut card: Value) -> anyhow::Result<()> {
    add(&mut card, true);
    let answer = home.post("/v1/card", &card).await?;
    let theirs = answer.json();
    is_fine(answer)?;
    is_card(&theirs)
}

fn names(features: &[String]) -> anyhow::Result<()> {
    let known: BTreeSet<&str> = REQUESTS.iter().map(|(feature, ..)| *feature).chain(["talk"]).collect();
    for name in features {
        ensure!(is_name(name), "“{name}” isn't a name for a feature");
        let is_own = name.contains('.');
        ensure!(is_own || known.contains(name.as_str()), "“{name}” isn't in the specification and has no domain");
    }
    let different: BTreeSet<&String> = features.iter().collect();
    ensure!(different.len() == features.len(), "one of them is there twice: {features:?}");
    Ok(())
}

async fn unknown(home: &Home) -> anyhow::Result<()> {
    let requests = [
        (Method::GET, format!("/v1/{NEW}/1")),
        (Method::POST, format!("/v1/{NEW}")),
        (Method::DELETE, "/v1/people".into()),
        (Method::GET, "/v99/people".into()),
    ];
    for (method, path) in requests {
        let status = home.ask(method.clone(), &path, "{}").await?.status;
        ensure!(status == StatusCode::NOT_IMPLEMENTED, "the answer to {method} {path} has status {status}");
    }
    Ok(())
}

fn path_of(path: &str) -> String {
    format!("/v1{}", path.replace("{id}", &Uuid::new_v4().to_string()))
}

async fn announced(home: &Home, features: &[String]) -> anyhow::Result<()> {
    for (feature, method, path) in REQUESTS {
        if !features.iter().any(|known| known == feature) {
            continue;
        }
        let path = path_of(path);
        let status = home.ask(method.parse()?, &path, "{}").await?.status;
        let is_known = status != StatusCode::NOT_IMPLEMENTED && !status.is_server_error();
        ensure!(is_known, "it announces “{feature}”, but the answer to {method} {path} has status {status}");
    }
    Ok(())
}

async fn lists(home: &Home) -> anyhow::Result<()> {
    for path in LISTS {
        let answer = home.get(&path_of(path)).await?;
        if answer.status == StatusCode::NOT_IMPLEMENTED {
            continue;
        }
        let list = answer.json();
        is_fine(answer).with_context(|| format!("GET {path}"))?;
        ensure!(list["items"].is_array(), "the answer to GET {path} is {list}");
        let next = &list["next"];
        ensure!(next.is_null() || next.is_string(), "“next” is {next} in the answer to GET {path}");
    }
    Ok(())
}

async fn news(home: &Home) -> anyhow::Result<()> {
    let mut news = json!({ "topics": ["people", NEW, "posts"] });
    add(&mut news, true);
    is_fine(home.post("/v1/changed", &news).await?)
}

async fn not_shared(home: &Home) -> anyhow::Result<()> {
    for (_, method, path) in REQUESTS.into_iter().filter(|(.., path)| path.contains("{id}")) {
        let path = path_of(path);
        let answer = home.ask(method.parse()?, &path, "{}").await?;
        if answer.status != StatusCode::NOT_IMPLEMENTED {
            is_refused(&answer).with_context(|| format!("{method} {path}"))?;
        }
    }
    Ok(())
}

async fn senseless(home: &Home) -> anyhow::Result<()> {
    let bodies = [
        String::new(),
        "{".into(),
        "null".into(),
        r#"{ "topics": "people" }"#.into(),
        r#"{ "topics": ["\ud800"] }"#.into(),
        "[".repeat(50_000),
        format!("{}1{}", r#"{"topics":"#.repeat(9_000), "}".repeat(9_000)),
    ];
    for body in bodies {
        let start: String = body.chars().take(40).collect();
        let answer = home.ask(Method::POST, "/v1/changed", body).await?;
        is_refused(&answer).with_context(|| format!("POST /v1/changed with “{start}”"))?;
    }
    // It may hang up on this one, because nobody has to listen to all of it.
    _ = home.ask(Method::POST, "/v1/changed", vec![b' '; 50 << 20]).await;
    is_fine(home.get("/v1/people").await?)
}

async fn madness(home: &Home) -> anyhow::Result<()> {
    /// How long to look at what it does with that, and how often it may ask for one thing meanwhile. A hub that tries again
    /// at once, and again, keeps both busy forever.
    const LOOK: Duration = Duration::from_secs(8);
    const MOST: usize = 2500;

    home.go_mad();
    let topics = ["people", "shared", "photos", "files", "posts", "chats", "calls", "calendars", "screens"];
    for _ in 0..8 {
        is_fine(home.post("/v1/changed", &json!({ "topics": topics })).await?)?;
        tokio::time::sleep(LOOK / 8).await;
    }
    if let Some((path, times)) = home.asked().iter().find(|(_, times)| **times > MOST) {
        bail!("it asked for {path} {times} times in {} seconds", LOOK.as_secs());
    }
    is_fine(home.get("/v1/people").await?)
}

async fn goodbye(home: &Home) -> anyhow::Result<()> {
    is_fine(home.post("/v1/goodbye", &Value::Null).await?)?;
    match home.get("/v1/people").await {
        Ok(answer) => is_refused(&answer),
        // It has hung up.
        Err(_) => Ok(()),
    }
}
