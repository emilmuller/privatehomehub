//! The map of the world, as far as somebody at home has looked at it.
//!
//! Whoever delivers a map learns what people look at, and on a map with somebody's position that is where they are. So
//! the hub fetches it in large pieces ([`hub_map::Piece`]) and keeps them. Apps get whole pieces too, so the hub does
//! not learn more than that either.
//!
//! The map is one file of 130 GB that Protomaps makes from OpenStreetMap and Source Cooperative hosts for everybody.
//! It is a PMTiles archive, which can be read in parts: directories say where each tile is, and the tiles of a piece
//! lie next to each other.

mod archive;

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use axum::{
    Router,
    extract::{FromRef, Path, State},
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
    routing::get,
};
use bytes::Bytes;
use hub_map::{Map, Pack, Piece, Spot, Tile};
use hub_web::{ApiError, Gate, SignedIn};
use tokio::sync::Mutex as Slow;

use archive::Archive;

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
    /// Several people often want the same piece at the same time. It is fetched once.
    fetching: Mutex<HashMap<Piece, Arc<Slow<()>>>>,
}

impl Atlas {
    /// `folder` is for this alone. Nothing in it is worth a backup. `map` is the address of another map than usual.
    pub fn new(folder: PathBuf, map: Option<String>) -> anyhow::Result<Self> {
        fs::create_dir_all(&folder)?;
        Ok(Self(Arc::new(Inner {
            folder,
            archive: Archive::new(map.unwrap_or_else(|| archive::MAP.into()))?,
            fetching: Mutex::default(),
        })))
    }

    fn file(&self, piece: Piece) -> PathBuf {
        self.0.folder.join(format!("{}-{}-{}.map", piece.level, piece.x, piece.y))
    }

    pub async fn piece(&self, piece: Piece) -> anyhow::Result<Bytes> {
        let file = self.file(piece);
        if let Ok(kept) = tokio::fs::read(&file).await {
            let age = fs::metadata(&file).and_then(|about| about.modified()).ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age > RENEW_AFTER) {
                let this = self.clone();
                tokio::spawn(async move {
                    if let Err(error) = this.fetch(piece, true).await {
                        tracing::debug!("An old piece of the map could not be renewed: {error:#}");
                    }
                });
            }
            return Ok(kept.into());
        }
        // Goes on when the app that asked is closed in the meantime. The next one gets it at once.
        let this = self.clone();
        tokio::spawn(async move { this.fetch(piece, false).await }).await?
    }

    /// Says in words where something is, such as `Storgata, Grønland`. Looks at the map here, so nobody is asked. `unsure` is how many
    /// metres away from there it may be.
    pub async fn describe(&self, spot: Spot, unsure: f64) -> Option<String> {
        let tile = Tile::at(spot.on_map(), Tile::CLOSEST);
        let map = Map::default();
        // Far from every town, the names are only on the maps with less detail.
        for z in [Tile::CLOSEST, 11, 8] {
            let piece = Piece::with(tile.above(z));
            match self.piece(piece).await.and_then(|bytes| Ok(Pack::open(bytes)?)) {
                Ok(pack) => map.add(piece, pack, usize::MAX),
                Err(error) => tracing::debug!("A piece of the map is missing: {error:#}"),
            }
        }
        tokio::task::spawn_blocking(move || hub_map::describe(&map, spot, unsure)).await.ok()?
    }

    async fn fetch(&self, piece: Piece, again: bool) -> anyhow::Result<Bytes> {
        let turn = {
            let mut fetching = self.0.fetching.lock().unwrap_or_else(PoisonError::into_inner);
            fetching.entry(piece).or_default().clone()
        };
        let _turn = turn.lock().await;
        let file = self.file(piece);
        if !again && let Ok(kept) = tokio::fs::read(&file).await {
            return Ok(kept.into());
        }
        let fetched = self.0.archive.piece(piece).await;
        self.0.fetching.lock().unwrap_or_else(PoisonError::into_inner).remove(&piece);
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
    Router::new().route("/map/{level}/{x}/{y}", get(piece))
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
