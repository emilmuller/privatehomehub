//! Everything there is in a home, the way everybody who lives there gets to see it.
//!
//! Two of these can be compared, such as from before a home was lost and from after it was restored from a backup. It
//! goes through the front door like every app: a password that does not work, a chat that does not open and a photo that
//! does not load are all differences.

use std::{collections::BTreeMap, net::SocketAddr, path::Path, time::Duration};

use anyhow::Context;
use futures::{StreamExt, TryStreamExt, stream};
use hub_client::{
    Error, SentFile, Session,
    messenger::{Body, View},
    protocol::{
        ProblemCode,
        tables::{TableCard, TableView},
    },
};
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::family::sign_in;

/// Who looks at what, and what they get to see.
pub type Seen = BTreeMap<String, Value>;

/// What everybody can ask for besides [`hub_server::first_questions`].
const LISTS: &[&str] = &[
    "/assistant",
    "/hub/away",
    "/places",
    "/photos/order/spaces",
    "/posts?count=100",
    "/wall",
    "/wall/removed",
    "/notices/kinds",
    "/ai/settings",
    "/ai/ideas",
];

/// Where a list has its things, and what there is to ask about each of them.
const DETAILS: &[(&str, &str, &[&str])] = &[
    ("/people", "", &["/things/{}/fields"]),
    ("/files/tree", "/items", &["/files/{}", "/files/{}/details", "/files/{}/tags"]),
    ("/albums", "", &["/albums/{}?after=0"]),
    ("/posts?count=100", "/posts", &["/posts/{}", "/posts/{}/talk"]),
    ("/wall", "/notes", &["/posts/{}", "/posts/{}/talk"]),
    ("/papers", "", &["/papers/{}", "/papers/{}/pages"]),
    ("/ai/conversations", "", &["/ai/conversations/{}"]),
    ("/mail/drafts", "", &["/mail/drafts/{}"]),
];

/// What is different each time somebody looks.
const FLEETING: &[&str] = &[
    "cursor",
    "device_id",
    "last_seen_at",
    "seen_at",
    "here",
    "checked_at",
    "looked_at",
    "addresses",
    "is_looking",
    "began_at",
];

/// The same in a single answer. These devices look at the home themselves, and what they do is numbered and counted.
const FLEETING_IN: &[(&str, &[&str])] = &[
    ("/chats", &["epoch", "last", "era", "devices"]),
    ("/restore-points", &["size_bytes"]),
    // Some come around every few minutes.
    ("/ai/schedules", &["next_at", "last_at"]),
    // The things in the house go on living.
    ("/house", &["changed_at", "value", "level", "state"]),
    ("/house/automations", &["ran_at"]),
    // A storm is on its way from now on, and every look takes a little of the disk.
    ("/notices?time_zone=UTC", &["at", "text"]),
];

/// Tips about the disk of the computer and about the sky. They come and go by themselves, and a backup has neither.
const OUTSIDE: &[&str] = &["space:", "weather:"];

/// The things in the house are in this table.
const LIVING: &str = "house_devices";

const AT_ONCE: usize = 8;

/// `folder` is for what their devices remember meanwhile.
pub async fn look(hub: SocketAddr, people: &[&str], folder: &Path) -> anyhow::Result<Seen> {
    let mut seen = Seen::new();
    for name in people {
        let session = sign_in(hub, name).await?;
        let folder = tempfile::tempdir_in(folder)?;
        let looked = look_as(&session, folder.path()).await.with_context(|| format!("{name} could not look around"));
        session.sign_out().await?;
        seen.extend(looked?.into_iter().map(|(what, value)| (format!("{name} {what}"), value)));
    }
    Ok(seen)
}

async fn look_as(session: &Session, folder: &Path) -> anyhow::Result<Seen> {
    let mut seen = Seen::new();
    // Nobody can read the archive like this, and what is in it is in the chats below. Among the activities is all that the
    // hub does because somebody looks.
    let is_steady = |list: &&str| *list != "/chats/archive" && !list.starts_with("/activity");
    let lists = hub_server::first_questions().filter(is_steady);
    for list in lists.chain(LISTS.iter().copied()) {
        seen.insert(list.into(), ask(session, list).await?);
    }

    let details = DETAILS.iter().flat_map(|(list, place, details)| {
        let ids = ids(&seen[*list], place);
        ids.into_iter().flat_map(|id| details.iter().map(move |detail| detail.replace("{}", &id)))
    });
    let pages = seen["/wiki"].as_array().into_iter().flatten().map(|card| {
        let part = |name: &str| card[name].as_str().unwrap_or_default().to_owned();
        format!("/wiki/{}/pages/{}", part("of"), part("id"))
    });
    let details: Vec<String> = details.chain(pages).collect();
    let details: Vec<(String, Value)> = stream::iter(details)
        .map(async |path| ask(session, &path).await.map(|value| (path, value)))
        .buffer_unordered(AT_ONCE)
        .try_collect()
        .await?;
    seen.extend(details);

    seen.extend(calendars(session, &seen).await?);
    seen.extend(contents(session, &seen).await?);
    seen.extend(mail(session).await?);
    seen.extend(tables(session).await?);
    seen.extend(chats(session, folder).await?);
    for chat in session.old_chats().await? {
        for page in &chat.pages {
            let messages = session.old_page(chat.id, page.id).await?;
            seen.insert(format!("old chat {} page {}", chat.title, page.id), serde_json::to_value(messages)?);
        }
    }
    if let Some(Value::Array(devices)) = seen.get_mut("/devices") {
        devices.retain(|device| device["current"] != true);
    }
    for (path, names) in FLEETING_IN {
        seen.get_mut(*path).into_iter().for_each(|value| leave_out(names, value));
    }
    seen.values_mut().for_each(steady);
    Ok(seen)
}

/// The answer, or that there is none. Not everybody may ask everything.
async fn ask(session: &Session, path: &str) -> anyhow::Result<Value> {
    answer(session.get(path).await, path)
}

fn answer(answer: Result<Value, Error>, path: &str) -> anyhow::Result<Value> {
    match answer {
        Err(Error::Refused(problem)) => Ok(refused(&problem.code)),
        other => other.with_context(|| format!("there is no answer to {path}")),
    }
}

fn refused(code: &ProblemCode) -> Value {
    json!(format!("refused: {code:?}"))
}

fn ids(list: &Value, place: &str) -> Vec<String> {
    let things = list.pointer(place).and_then(Value::as_array);
    things.into_iter().flatten().filter_map(|thing| Some(thing["id"].as_str()?.to_owned())).collect()
}

/// Everything from a year ago until a year from now, and each calendar as a file.
async fn calendars(session: &Session, seen: &Seen) -> anyhow::Result<Seen> {
    let mut found = Seen::new();
    let whole = json!({ "from": "2026-01-01", "to": "2028-01-01", "time_zone": "Europe/Oslo" });
    let path = "/calendar/agenda";
    found.insert(path.into(), answer(session.post(path, &whole).await, path)?);
    for id in ids(&seen["/calendars"], "") {
        // The moment at which it was written is in every event.
        let lines =
            |file: String| file.lines().filter(|line| !line.starts_with("DTSTAMP")).collect::<Vec<_>>().join("\n");
        let file = match session.export_events(id.parse()?).await {
            Ok(file) => json!(lines(file)),
            Err(Error::Refused(problem)) => refused(&problem.code),
            Err(error) => return Err(error.into()),
        };
        found.insert(format!("/calendars/{id}/export"), file);
    }
    Ok(found)
}

fn fingerprint(bytes: &[u8]) -> Value {
    json!(format!("{} bytes, {}", bytes.len(), blake3::hash(bytes)))
}

async fn content(session: &Session, path: &str) -> anyhow::Result<Value> {
    match session.send(Method::GET, path, |request| request).await {
        Ok(response) => Ok(fingerprint(&response.bytes().await?)),
        Err(Error::Refused(problem)) => Ok(refused(&problem.code)),
        Err(error) => Err(error).with_context(|| format!("{path} does not load")),
    }
}

/// What is in all files, what photos look like when they are small, and how people look.
async fn contents(session: &Session, seen: &Seen) -> anyhow::Result<Seen> {
    let mut paths = Vec::new();
    for item in seen["/files/tree"]["items"].as_array().into_iter().flatten() {
        let id = item["id"].as_str().unwrap_or_default();
        match item["kind"].as_str() {
            Some("folder") => {}
            Some("photo" | "video") => {
                paths.extend(["content", "preview/small", "preview/large"].map(|what| format!("/files/{id}/{what}")))
            }
            _ => paths.push(format!("/files/{id}/content")),
        }
    }
    // Those of other homes are not in the tree.
    for (path, album) in seen.iter().filter(|(path, _)| path.starts_with("/albums/")) {
        let id = path.trim_start_matches("/albums/").split('?').next().unwrap_or_default();
        let is_lent =
            seen["/albums"].as_array().into_iter().flatten().any(|it| it["id"] == id && !it["home"].is_null());
        if is_lent {
            paths.extend(ids(album, "").iter().map(|id| format!("/files/{id}/content")));
        }
    }
    for person in seen["/people/pictures"].as_array().into_iter().flatten() {
        if let Some(id) = person["person"].as_str() {
            paths.push(format!("/people/{id}/picture"));
        }
    }
    stream::iter(paths)
        .map(async |path| content(session, &path).await.map(|value| (path, value)))
        .buffer_unordered(AT_ONCE)
        .try_collect()
        .await
}

async fn mail(session: &Session) -> anyhow::Result<Seen> {
    let mut found = Seen::new();
    let mut find = json!({});
    let mut lines = Vec::new();
    loop {
        let page = answer(session.post("/mail/threads/find", &find).await, "/mail/threads/find")?;
        let threads = page["threads"].as_array().cloned().unwrap_or_default();
        let last = threads.last().map(|last| json!({ "at": last["at"], "id": last["id"] }));
        lines.extend(threads);
        match last.filter(|_| page["has_more"] == true) {
            Some(last) => find = json!({ "after": last }),
            None => break,
        }
    }
    for id in ids(&json!(lines), "") {
        let path = format!("/mail/threads/{id}");
        let thread = ask(session, &path).await?;
        for mail in thread["mails"].as_array().into_iter().flatten() {
            let Some(id) = mail["id"].as_str() else { continue };
            for index in 0..mail["files"].as_array().map_or(0, Vec::len) {
                let path = format!("/mail/mails/{id}/files/{index}");
                found.insert(path.clone(), content(session, &path).await?);
            }
        }
        found.insert(path, thread);
    }
    found.insert("/mail/threads/find".into(), json!(lines));
    Ok(found)
}

/// Every table with its newest rows, as the wiki shows it. The hub's notes about its own tables say when it made them, and
/// it does that again when it is restored.
async fn tables(session: &Session) -> anyhow::Result<Seen> {
    let tables = session.tables().await?;
    let is_steady = |table: &&TableCard| table.name != LIVING && !table.name.starts_with('_');
    let mut found: Seen = stream::iter(tables.iter().filter(is_steady))
        .map(async |table| {
            let rows = session.table(&table.name, &TableView::default()).await?;
            anyhow::Ok((format!("/tables/rows?name={}", table.name), serde_json::to_value(rows)?))
        })
        .buffer_unordered(AT_ONCE)
        .try_collect()
        .await?;
    found.insert("/tables".into(), serde_json::to_value(&tables)?);
    Ok(found)
}

/// Every chat, opened on a device that was never in it before.
async fn chats(session: &Session, folder: &Path) -> anyhow::Result<Seen> {
    let chats = session.chats(folder).await?;
    let app = tokio::spawn({
        let (session, chats) = (session.clone(), chats.clone());
        async move { session.keep_up(&chats).await }
    });
    let there: Vec<Value> = session.get("/chats").await?;
    let mut view = chats.view();
    let is_there = |view: &View| view.online && view.chats.iter().filter(|chat| !chat.gone).count() >= there.len();
    let opened = tokio::time::timeout(Duration::from_secs(60), view.wait_for(is_there)).await;
    opened.context("the chats do not open")??;
    // The archive comes last.
    loop {
        match tokio::time::timeout(Duration::from_secs(2), view.changed()).await {
            Ok(changed) => changed?,
            Err(_) => break,
        }
    }
    let view = view.borrow_and_update().clone();
    app.abort();

    let mut found = Seen::new();
    for chat in &view.chats {
        let mut messages = Vec::new();
        for message in chat.messages.iter() {
            if let Body::Text { files, .. } = &message.body {
                let previews = files.iter().filter_map(|file| file.preview.as_ref());
                let previews = previews.map(|preview| SentFile { id: preview.id, key: preview.key.clone() });
                for file in files.iter().map(SentFile::from).chain(previews) {
                    let content = match session.chat_file(chat.id, &file).await {
                        Ok(content) => fingerprint(&content),
                        Err(error) => json!(error.to_string()),
                    };
                    found.insert(format!("chat {} file {}", chat.id, file.id), content);
                }
            }
            // Devices come and go, and what they do to the chat is numbered, too.
            messages.push(json!([message.at, message.name, format!("{:?}", message.body)]));
        }
        let members: Vec<_> = chat.members.iter().map(|member| (&member.name, format!("{:?}", member.role))).collect();
        let shown = json!({ "title": chat.title, "emblem": chat.emblem, "members": members, "messages": messages });
        found.insert(format!("chat {}", chat.id), shown);
    }
    Ok(found)
}

/// Leaves out what is different each time somebody looks, and puts what has no order into one.
fn steady(value: &mut Value) {
    leave_out(FLEETING, value);
    sort(value);
}

fn leave_out(names: &[&str], value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|name, _| !names.contains(&name.as_str()));
            fields.values_mut().for_each(|value| leave_out(names, value));
        }
        Value::Array(items) => {
            items.retain(|item| !is_outside(item));
            items.iter_mut().for_each(|value| leave_out(names, value));
        }
        _ => {}
    }
}

fn is_outside(item: &Value) -> bool {
    let id = item["id"].as_str().or_else(|| item["thing"]["id"].as_str());
    id.is_some_and(|id| OUTSIDE.iter().any(|kind| id.starts_with(kind)))
}

fn sort(value: &mut Value) {
    match value {
        Value::Object(fields) => fields.values_mut().for_each(sort),
        Value::Array(items) => {
            items.iter_mut().for_each(sort);
            if items.iter().all(|item| item["id"].is_string()) {
                items.sort_by_key(|item| item["id"].as_str().and_then(|id| id.parse::<Uuid>().ok()));
            }
        }
        _ => {}
    }
}

/// What is not the same, in words. What is only there afterwards counts as well.
pub fn differences(before: &Seen, after: &Seen) -> Vec<String> {
    let mut differences = Vec::new();
    for (what, one) in before {
        match after.get(what) {
            None => differences.push(format!("{what} is missing")),
            Some(other) => differ(what, one, other, &mut differences),
        }
    }
    differences.extend(after.keys().filter(|what| !before.contains_key(*what)).map(|what| format!("{what} is new")));
    differences
}

fn differ(what: &str, one: &Value, other: &Value, differences: &mut Vec<String>) {
    match (one, other) {
        (Value::Object(a), Value::Object(b)) => {
            for name in a.keys().chain(b.keys().filter(|name| !a.contains_key(*name))) {
                let nothing = Value::Null;
                let (a, b) = (a.get(name).unwrap_or(&nothing), b.get(name).unwrap_or(&nothing));
                differ(&format!("{what} {name}"), a, b, differences);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (n, (a, b)) in a.iter().zip(b).enumerate() {
                differ(&format!("{what} [{n}]"), a, b, differences);
            }
        }
        _ if one == other || is_as_good_as(one, other) => {}
        _ => {
            let short = |value: &Value| value.to_string().chars().take(300).collect::<String>();
            differences.push(format!("{what}: {} became {}", short(one), short(other)));
        }
    }
}

/// Where the moon is differs in the last digits between two systems, because each has its own sine.
fn is_as_good_as(one: &Value, other: &Value) -> bool {
    let (Some(one), Some(other)) = (one.as_f64(), other.as_f64()) else { return false };
    (one - other).abs() <= one.abs() * 1e-12
}
