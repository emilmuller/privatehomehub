//! Staying connected to Immich, with a made-up one that speaks as the real one does.

mod common;

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{BuildHasher, BuildHasherDefault},
    io::Cursor,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use common::{TestHub, family, refusal};
use hub_client::{
    Error, Session,
    protocol::{
        ProblemCode,
        sources::{ChangeSource, NewSource, Service, Source, SourceState},
    },
};
use serde_json::{Value, json};
use uuid::Uuid;

const KEY: &str = "the key";
const ME: &str = "11111111-1111-4111-8111-111111111111";

#[derive(Default)]
struct There {
    assets: BTreeMap<String, Value>,
    /// Name, when it changed, and what is in it.
    albums: BTreeMap<String, (String, u32, Vec<String>)>,
    /// By what is asked for, with `?edited` for edited ones.
    files: BTreeMap<String, Vec<u8>>,
    changes: u32,
    downloads: u32,
    is_away: bool,
    /// These break off halfway.
    broken: Vec<String>,
}

type Shared = Arc<Mutex<There>>;

fn at(change: u32) -> String {
    format!("2026-12-01T10:{:02}:{:02}.000Z", change / 60, change % 60)
}

impl There {
    fn change(&mut self) -> u32 {
        self.changes += 1;
        self.changes
    }

    fn put(&mut self, id: &str, file: &str, content: Vec<u8>, more: Value) {
        let mut asset = json!({
            "id": id, "ownerId": ME, "originalFileName": file, "type": "IMAGE", "visibility": "timeline",
            "fileCreatedAt": "2024-05-01T10:00:00.000Z", "isFavorite": false, "isTrashed": false, "isOffline": false,
            "livePhotoVideoId": null, "people": [],
            "exifInfo": { "dateTimeOriginal": "2024-05-01T10:00:00+00:00", "latitude": null, "longitude": null, "description": "" },
        });
        self.files.insert(id.into(), content);
        more.as_object().unwrap().iter().for_each(|(name, value)| asset[name] = value.clone());
        asset["updatedAt"] = at(self.change()).into();
        self.assets.insert(id.into(), asset);
    }

    fn edit(&mut self, id: &str, name: &str, value: Value) {
        let change = at(self.change());
        let asset = self.assets.get_mut(id).unwrap();
        asset[name] = value;
        asset["updatedAt"] = change.into();
    }

    fn album(&mut self, id: &str, name: &str, assets: &[&str]) {
        let change = self.change();
        self.albums.insert(id.into(), (name.into(), change, assets.iter().map(|&id| id.into()).collect()));
    }
}

async fn door(State(there): State<Shared>, request: Request, next: Next) -> Response {
    if there.lock().unwrap().is_away {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let has_key = request.headers().get("x-api-key").is_some_and(|key| key == KEY);
    if !has_key && request.uri().path() != "/api/server/ping" {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "Invalid API key" }))).into_response();
    }
    next.run(request).await
}

async fn search(State(there): State<Shared>, Json(what): Json<Value>) -> Json<Value> {
    let there = there.lock().unwrap();
    let mut all: Vec<&Value> = match what["albumIds"].as_array() {
        Some(albums) => {
            there.albums[albums[0].as_str().unwrap()].2.iter().filter_map(|id| there.assets.get(id)).collect()
        }
        None => there.assets.values().collect(),
    };
    if let Some(visibility) = what["visibility"].as_str() {
        all.retain(|asset| asset["visibility"] == visibility);
    }
    if let Some(after) = what["updatedAfter"].as_str() {
        let after: jiff::Timestamp = after.parse().unwrap();
        all.retain(|asset| asset["updatedAt"].as_str().unwrap().parse::<jiff::Timestamp>().unwrap() >= after);
    }
    // Small pages, so that there are several.
    let (page, size) = (what["page"].as_u64().unwrap_or(1) as usize, 2);
    let items: Vec<_> = all.iter().skip((page - 1) * size).take(size).collect();
    let next = (all.len() > page * size).then(|| (page + 1).to_string());
    Json(json!({ "assets": { "count": items.len(), "items": items, "nextPage": next } }))
}

async fn original(
    State(there): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let mut there = there.lock().unwrap();
    there.downloads += 1;
    let name = if query.contains_key("edited") { format!("{id}?edited") } else { id };
    let Some(content) = there.files.get(&name).cloned() else { return StatusCode::NOT_FOUND.into_response() };
    if there.broken.contains(&name) {
        let half = content[..content.len() / 2].to_vec();
        let pieces = [Ok(half), Err(std::io::Error::other("the cable is gone"))];
        return axum::body::Body::from_stream(futures::stream::iter(pieces)).into_response();
    }
    content.into_response()
}

async fn immich() -> (SocketAddr, Shared) {
    let there = Shared::default();
    let albums = async |State(there): State<Shared>| {
        let there = there.lock().unwrap();
        let albums = there.albums.iter().map(|(id, (name, change, assets))| {
            json!({ "id": id, "albumName": name, "updatedAt": at(*change), "assetCount": assets.len() })
        });
        Json(albums.collect::<Vec<_>>())
    };
    let router = Router::new()
        .route("/api/server/ping", get(async || Json(json!({ "res": "pong" }))))
        .route("/api/users/me", get(async || Json(json!({ "id": ME, "name": "Emil", "email": "emil@example.com" }))))
        .route("/api/albums", get(albums))
        .route("/api/search/metadata", post(search))
        .route("/api/assets/{id}/original", get(original))
        .layer(middleware::from_fn_with_state(there.clone(), door))
        .with_state(there.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (address, there)
}

fn photo(seed: u8) -> Vec<u8> {
    // Each looks completely different. Several of nearly the same would count as one in an album.
    let picture = image::RgbImage::from_fn(300, 200, |x, y| {
        let square = BuildHasherDefault::<DefaultHasher>::default().hash_one((x / 50, y / 50, seed));
        image::Rgb([square as u8, (square >> 8) as u8, (square >> 16) as u8])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

async fn until(session: &Session, id: Uuid, fits: impl Fn(&Source) -> bool) -> Source {
    let mut last = None;
    for _ in 0..200 {
        last = session.sources().await.unwrap().into_iter().find(|source| source.id == id);
        if let Some(source) = last.as_ref().filter(|source| fits(source)) {
            return source.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("it stays like this: {last:?}");
}

fn new(address: impl ToString, key: &str) -> NewSource {
    NewSource { service: Service::Immich, address: address.to_string(), key: key.into(), stay_connected: true }
}

async fn look(session: &Session, id: Uuid) -> Source {
    session.look_now(id).await.unwrap();
    until(session, id, |source| source.state == SourceState::Done).await
}

async fn names(session: &Session) -> Vec<String> {
    let mut names: Vec<_> = session.photos(None, None).await.unwrap().into_iter().map(|file| file.name).collect();
    names.sort_unstable();
    names
}

#[tokio::test]
async fn staying_connected_to_immich() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (address, there) = immich().await;
    {
        let mut there = there.lock().unwrap();
        let told = json!({
            "isFavorite": true, "people": [{ "name": "anna" }, { "name": "Someone else" }, { "name": "" }],
            "exifInfo": { "dateTimeOriginal": "2023-07-01T12:00:00+00:00", "latitude": 59.5, "longitude": 10.25, "description": "Ice cream" },
        });
        there.put("a1", "ice.jpg", photo(1), told);
        there.put("a2", "live.heic.jpg", photo(2), json!({ "livePhotoVideoId": "v2" }));
        there.put("v2", "live.mov", b"it moves".to_vec(), json!({ "visibility": "hidden", "type": "VIDEO" }));
        there.put("a3", "edited.jpg", photo(3), json!({ "isEdited": true }));
        there.files.insert("a3?edited".into(), photo(30));
        there.put("a4", "old.jpg", photo(4), json!({ "visibility": "archive" }));
        there.put("a5", "trash.jpg", photo(5), json!({ "isTrashed": true }));
        there.put("a6", "theirs.jpg", photo(6), json!({ "ownerId": "someone else" }));
        there.album("s", "Summer", &["a1", "a2", "a6"]);
    }

    // What people type is enough, and what is wrong is said in words.
    let refused = |result: Result<Source, Error>| match result.unwrap_err() {
        Error::Refused(problem) if problem.code == ProblemCode::Refused => problem.title,
        other => panic!("{other:?}"),
    };
    assert!(refused(emil.add_source(&new(address, "wrong")).await).contains("key"));
    assert!(refused(emil.add_source(&new("127.0.0.1:1", KEY)).await).contains("isn't responding"));
    let source = emil.add_source(&new(format!("http://{address}/photos"), KEY)).await.unwrap();
    assert_eq!((source.address, source.account.as_str()), (format!("http://{address}"), "emil@example.com"));
    let id = source.id;
    let source = until(&emil, id, |source| source.state == SourceState::Done).await;
    assert_eq!((source.here, source.waiting, source.failed), (4, 0, 0));
    assert_eq!(emil.add_source(&new(address, KEY)).await.unwrap().id, id);

    assert_eq!(names(&emil).await, ["edited.jpg", "ice.jpg", "live.heic.jpg", "old.jpg"]);
    let files = emil.photos(None, None).await.unwrap();
    let find = |name: &str| files.iter().find(|file| file.name == name).unwrap().id;
    let ice = emil.details(find("ice.jpg")).await.unwrap();
    assert_eq!((ice.file.taken_at.to_string().as_str(), ice.file.place), ("2023-07-01T12:00:00Z", Some((59.5, 10.25))));
    assert_eq!((ice.talk.hearts.len(), ice.talk.comments[0].text.as_str(), ice.albums.len()), (1, "Ice cream", 1));
    assert_eq!(ice.tags.iter().map(|tag| tag.tag.name.as_str()).collect::<Vec<_>>(), ["Anna"]);
    let live = emil.details(find("live.heic.jpg")).await.unwrap();
    assert_eq!(emil.content(live.parts[0].id, 0..100).await.unwrap(), "it moves");
    let edited = emil.details(find("edited.jpg")).await.unwrap();
    assert!(emil.content(edited.file.id, 0..1 << 20).await.unwrap() == photo(30));
    assert!(emil.content(edited.parts[0].id, 0..1 << 20).await.unwrap() == photo(3));

    // It is nobody else's business.
    assert!(anna.photos(None, None).await.unwrap().is_empty() && anna.sources().await.unwrap().is_empty());
    assert_eq!(refusal(anna.look_now(id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(anna.remove_source(id).await.unwrap_err()), ProblemCode::NotFound);

    // Later, there is more, something changed there, and something here.
    let downloads = there.lock().unwrap().downloads;
    emil.move_to_trash(find("old.jpg")).await.unwrap();
    emil.erase(find("old.jpg")).await.unwrap();
    {
        let mut there = there.lock().unwrap();
        there.put("a7", "new.jpg", photo(7), json!({}));
        there.edit("a1", "isFavorite", false.into());
        there.edit("a2", "isFavorite", true.into());
        there.edit("a4", "isFavorite", true.into());
        there.album("s", "Summer", &["a1", "a2", "a3", "a7"]);
        there.assets.remove("a3");
    }
    look(&emil, id).await;
    assert_eq!(names(&emil).await, ["edited.jpg", "ice.jpg", "live.heic.jpg", "new.jpg"]);
    assert_eq!(there.lock().unwrap().downloads, downloads + 1);
    assert_eq!(emil.details(find("ice.jpg")).await.unwrap().talk.hearts.len(), 0);
    assert_eq!(emil.details(find("live.heic.jpg")).await.unwrap().talk.hearts.len(), 1);
    assert_eq!(emil.albums().await.unwrap()[0].count, 3);

    // It is away for a while, and one photo does not work.
    {
        let mut there = there.lock().unwrap();
        there.is_away = true;
        there.put("a8", "later.jpg", photo(8), json!({}));
        there.put("a9", "broken.jpg", photo(9), json!({}));
        there.broken.push("a9".into());
    }
    emil.look_now(id).await.unwrap();
    until(&emil, id, |source| matches!(source.state, SourceState::Trouble { .. })).await;
    there.lock().unwrap().is_away = false;
    emil.look_now(id).await.unwrap();
    let source = until(&emil, id, |source| source.failed == 1).await;
    assert_eq!(source.waiting, 0);
    assert!(names(&emil).await.contains(&"later.jpg".to_owned()));
    assert!(!names(&emil).await.contains(&"broken.jpg".to_owned()));
    there.lock().unwrap().broken.clear();
    let hub = hub.restart().await;
    let source = look(&emil, id).await;
    assert_eq!((source.here, source.failed), (6, 0));
    assert!(names(&emil).await.contains(&"broken.jpg".to_owned()));

    // Paused, nothing comes. Without the connection, everything stays, and connecting again brings nothing twice.
    emil.change_source(id, &ChangeSource { paused: Some(true), ..Default::default() }).await.unwrap();
    there.lock().unwrap().put("b1", "paused.jpg", photo(10), json!({}));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = names(&emil).await;
    assert!(!before.contains(&"paused.jpg".to_owned()));
    emil.remove_source(id).await.unwrap();
    assert!(emil.sources().await.unwrap().is_empty());
    assert_eq!(names(&emil).await, before);
    there.lock().unwrap().assets.remove("b1");
    let once = NewSource { stay_connected: false, ..new(address, KEY) };
    let again = emil.add_source(&once).await.unwrap().id;
    until(&emil, again, |source| source.state == SourceState::Done).await;
    assert_eq!(names(&emil).await, before);
    hub.running.stop().await.unwrap();
}
