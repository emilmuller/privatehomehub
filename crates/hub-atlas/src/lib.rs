//! The map of the world, as far as somebody at home has looked at it.
//!
//! Whoever delivers a map learns what people look at, and on a map with somebody's position that is where they are. So
//! the hub fetches it in large pieces ([`hub_map::Piece`]) and keeps them. Apps get whole pieces too, so the hub does
//! not learn more than that either.
//!
//! The map is one file of 130 GB that Protomaps makes from OpenStreetMap and Source Cooperative hosts for everybody.
//! It is a PMTiles archive, which can be read in parts: directories say where each tile is, and the tiles of a piece
//! lie next to each other.
//!
//! What a map does not say, such as the address of every house, comes from Overture in the same way: a [`Town`] at a time.
//! Searching happens here, in the towns that somebody has looked at, so no search engine hears of it either.

mod archive;
mod overture;
mod search;

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt, stream};
use hub_map::{Map, Pack, Piece, Route, Spot, Tile, Town, Way};
use hub_protocol::{FindPlaces, MapPlace};
use hub_web::{ApiError, Gate, SignedIn};
use serde::Deserialize;
use tokio::sync::Mutex as Slow;

use archive::Archive;
use overture::Overture;
use search::Around;

/// Streets and houses change slowly. An older piece is still shown while a new one is fetched.
const RENEW_AFTER: Duration = Duration::from_secs(120 * 24 * 60 * 60);
/// What has not been looked at for the longest time goes first. This is a hundred cities.
const ROOM: u64 = 3 << 30;

/// Cheap to clone.
#[derive(Clone)]
pub struct Atlas(Arc<Inner>);

struct Inner {
    folder: PathBuf,
    archive: Archive,
    overture: Overture,
    /// Several people often want the same part at the same time. It is fetched once.
    fetching: Mutex<HashMap<Part, Arc<Slow<()>>>>,
    /// The towns that were searched last, ready to be searched again.
    towns: Mutex<Vec<(Tile, Arc<Around>)>>,
}

/// Something that is fetched and kept as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Piece(Piece),
    /// The houses in this square, as JSON packed with gzip.
    Town(Tile),
}

impl Atlas {
    /// `folder` is for this alone. Nothing in it is worth a backup. `map` is the address of another map than usual.
    pub fn new(folder: PathBuf, map: Option<String>) -> anyhow::Result<Self> {
        fs::create_dir_all(&folder)?;
        let overture = Overture::new(folder.join("overture.json"))?;
        Ok(Self(Arc::new(Inner {
            folder,
            overture,
            towns: Mutex::default(),
            archive: Archive::new(map.unwrap_or_else(|| archive::MAP.into()))?,
            fetching: Mutex::default(),
        })))
    }

    fn file(&self, part: Part) -> PathBuf {
        self.0.folder.join(match part {
            Part::Piece(Piece { level, x, y }) => format!("{level}-{x}-{y}.map"),
            Part::Town(Tile { x, y, .. }) => format!("{x}-{y}.town"),
        })
    }

    pub async fn piece(&self, piece: Piece) -> anyhow::Result<Bytes> {
        self.part(Part::Piece(piece)).await
    }

    /// The houses in one of the squares of [`Town::LEVEL`], packed the way an app gets it.
    pub async fn town(&self, square: Tile) -> anyhow::Result<Bytes> {
        self.part(Part::Town(square)).await
    }

    async fn part(&self, part: Part) -> anyhow::Result<Bytes> {
        let file = self.file(part);
        if let Ok(kept) = tokio::fs::read(&file).await {
            let age = fs::metadata(&file).and_then(|about| about.modified()).ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age > RENEW_AFTER) {
                let this = self.clone();
                tokio::spawn(async move {
                    if let Err(error) = this.fetch(part, true).await {
                        tracing::debug!("An old piece of the map could not be renewed: {error:#}");
                    }
                });
            }
            return Ok(kept.into());
        }
        // Goes on when the app that asked is closed in the meantime. The next one gets it at once.
        let this = self.clone();
        tokio::spawn(async move { this.fetch(part, false).await }).await?
    }

    /// Says in words where something is, such as `Storgata, Grønland`. Looks at the map here, so nobody is asked. `unsure` is how many
    /// metres away from there it may be.
    pub async fn describe(&self, spot: Spot, unsure: f64) -> Option<String> {
        let tile = Tile::at(spot.on_map(), Tile::STREETS);
        let map = Map::default();
        // Far from every town, the names are only on the maps with less detail.
        for z in [Tile::STREETS, 11, 8] {
            let piece = Piece::with(tile.above(z));
            match self.piece(piece).await.and_then(|bytes| Ok(Pack::open(bytes)?)) {
                Ok(pack) => map.add(piece, pack, usize::MAX),
                Err(error) => tracing::debug!("A piece of the map is missing: {error:#}"),
            }
        }
        tokio::task::spawn_blocking(move || hub_map::describe(&map, spot, unsure)).await.ok()?
    }

    /// The way from one place to another, found here on the map. `None` if there is none, or if it is too far.
    pub async fn route(&self, from: Spot, to: Spot, way: Way) -> anyhow::Result<Option<Route>> {
        let Some(needed) = hub_map::needed(from, to, way) else { return Ok(None) };
        let pieces = stream::iter(needed).map(async |piece| {
            let pack = Pack::open(self.piece(piece).await?)?;
            anyhow::Ok((piece, pack))
        });
        let pieces: Vec<_> = pieces.buffer_unordered(4).try_collect().await?;
        let find = move || {
            let map = Map::default();
            pieces.into_iter().for_each(|(piece, pack)| map.add(piece, pack, usize::MAX));
            hub_map::route(&map, from, to, way)
        };
        Ok(tokio::task::spawn_blocking(find).await?)
    }

    async fn fetch(&self, part: Part, again: bool) -> anyhow::Result<Bytes> {
        let turn = {
            let mut fetching = self.0.fetching.lock().unwrap_or_else(PoisonError::into_inner);
            fetching.entry(part).or_default().clone()
        };
        let _turn = turn.lock().await;
        let file = self.file(part);
        if !again && let Ok(kept) = tokio::fs::read(&file).await {
            return Ok(kept.into());
        }
        let fetched = match part {
            Part::Piece(piece) => self.0.archive.piece(piece).await,
            Part::Town(square) => match self.0.overture.town(square).await {
                Ok(town) => tokio::task::spawn_blocking(move || town.pack()).await.map_err(Into::into),
                Err(error) => Err(error),
            },
        };
        self.0.fetching.lock().unwrap_or_else(PoisonError::into_inner).remove(&part);
        let fetched = Bytes::from(fetched?);
        let (this, bytes) = (self.clone(), fetched.clone());
        tokio::task::spawn_blocking(move || {
            let kept = this.make_room(bytes.len() as u64).and_then(|()| {
                let unfinished = file.with_extension("part");
                fs::write(&unfinished, &bytes)?;
                fs::rename(&unfinished, &file)
            });
            if let Err(error) = kept {
                tracing::warn!("A piece of the map could not be kept: {error}");
            }
        })
        .await?;
        Ok(fetched)
    }

    fn make_room(&self, needed: u64) -> std::io::Result<()> {
        let mut kept = Vec::new();
        for entry in fs::read_dir(&self.0.folder)? {
            let entry = entry?;
            // The index of all addresses is small, and it takes long to make.
            if entry.path().extension().is_some_and(|kind| kind == "json") {
                continue;
            }
            let about = entry.metadata()?;
            // Some disks do not note when something was read. Then the oldest piece goes.
            let used = about.accessed().or_else(|_| about.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            kept.push((used, about.len(), entry.path()));
        }
        kept.sort();
        let mut size: u64 = kept.iter().map(|(_, size, _)| size).sum();
        for (_, its_size, path) in kept {
            if size + needed <= ROOM {
                break;
            }
            fs::remove_file(path)?;
            size -= its_size;
        }
        Ok(())
    }
}

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Atlas: FromRef<S>,
{
    Router::new()
        .route("/map/{level}/{x}/{y}", get(piece))
        .route("/map/towns/{x}/{y}", get(town))
        .route("/map/search", get(search))
        .route("/map/at", get(what_is_at))
        .route("/map/find", post(find))
        .route("/map/route", get(route))
}

async fn town(State(atlas): State<Atlas>, _: SignedIn, Path((x, y)): Path<(u32, u32)>) -> Result<Response, ApiError> {
    if x >> Town::LEVEL != 0 || y >> Town::LEVEL != 0 {
        return Err(ApiError::not_found());
    }
    let bytes = atlas.town(Tile { z: Town::LEVEL, x, y }).await?;
    Ok(([(CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

#[derive(Deserialize)]
struct Search {
    words: String,
    /// Where whoever searches looks at the moment.
    latitude: f64,
    longitude: f64,
}

async fn search(
    State(atlas): State<Atlas>,
    _: SignedIn,
    Query(Search { words, latitude, longitude }): Query<Search>,
) -> Result<Json<Vec<MapPlace>>, ApiError> {
    if words.len() > 200 {
        return Err(ApiError::bad_request("a search needs only a few words"));
    }
    Ok(Json(atlas.search(&words, on_earth(latitude, longitude)?).await))
}

fn on_earth(latitude: f64, longitude: f64) -> Result<Spot, ApiError> {
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return Err(ApiError::bad_request("this is no place on Earth"));
    }
    Ok(Spot { latitude, longitude })
}

#[derive(Deserialize)]
struct At {
    latitude: f64,
    longitude: f64,
    /// Of what somebody clicked on. Empty for a place without one.
    #[serde(default)]
    name: String,
}

async fn what_is_at(
    State(atlas): State<Atlas>,
    _: SignedIn,
    Query(At { latitude, longitude, name }): Query<At>,
) -> Result<Json<MapPlace>, ApiError> {
    Ok(Json(atlas.look(on_earth(latitude, longitude)?, &name).await))
}

/// Several at once, in the same order.
async fn find(
    State(atlas): State<Atlas>,
    _: SignedIn,
    Json(FindPlaces { places, latitude, longitude }): Json<FindPlaces>,
) -> Result<Json<Vec<Option<MapPlace>>>, ApiError> {
    let here = on_earth(latitude, longitude)?;
    if places.len() > 100 {
        return Err(ApiError::bad_request("these are too many places at once"));
    }
    let found = stream::iter(places).map(|words| {
        let atlas = atlas.clone();
        async move { atlas.find(&words, here).await }
    });
    Ok(Json(found.buffered(3).collect().await))
}

#[derive(Deserialize)]
struct Directions {
    /// Latitude and longitude.
    from: String,
    to: String,
    way: Way,
}

async fn route(
    State(atlas): State<Atlas>,
    _: SignedIn,
    Query(Directions { from, to, way }): Query<Directions>,
) -> Result<Json<Option<Route>>, ApiError> {
    let spot = |text: &str| {
        let parts = text.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        let (latitude, longitude) = parts.ok_or_else(|| ApiError::bad_request("a way needs two places"))?;
        on_earth(latitude, longitude)
    };
    Ok(Json(atlas.route(spot(&from)?, spot(&to)?, way).await?))
}

async fn piece(
    State(atlas): State<Atlas>,
    _: SignedIn,
    Path((level, x, y)): Path<(u8, u32, u32)>,
) -> Result<Response, ApiError> {
    let piece = Piece { level, x, y };
    if !piece.exists() {
        return Err(ApiError::not_found());
    }
    let bytes = atlas.piece(piece).await?;
    Ok(([(CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}
