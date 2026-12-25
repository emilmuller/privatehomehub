//! Albums and other sets of photos that homes share with each other.
//!
//! Photos stay where they are. The other home gets the list, asks for each photo when somebody looks at it, and never
//! learns where it was taken.

use std::{collections::HashMap, ops::Range, time::Duration};

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use futures::TryStreamExt;
use hub_blobs::ByteStream;
use hub_homes::{HomeNews, HomesError, Share};
use hub_media::{Blot, Ink};
use hub_protocol::{
    Album, Destination, File, FileKind, HomeOf, NewUpload, PreviewSize, Space, WallPhoto, clean_name, homes::Access,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, PAGE, blob_id, clean_file_name, items},
    previews::BlobReader,
};

/// What this is called in the list of what a home may see.
pub(crate) const AREA: &str = "photos";

/// What one home can make another one remember.
const MOST_ALBUMS: usize = 2000;
const MOST_PHOTOS: usize = 100_000;

/// An album, as other homes hear of it.
#[derive(Debug, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct Lent {
    pub id: Uuid,
    pub name: String,
    /// Another one whenever something in it is another one.
    pub version: String,
}

/// A photo or video, as other homes hear of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LentPhoto {
    pub(crate) id: Uuid,
    pub(crate) is_video: bool,
    name: String,
    mime: String,
    size: u64,
    width: Option<u32>,
    height: Option<u32>,
    seconds: Option<f32>,
    taken_at: Timestamp,
    added_at: Timestamp,
    glimpse: Option<hub_protocol::Bytes>,
    has_preview: bool,
    moves: bool,
    /// Another one whenever the picture is another one.
    picture: String,
}

impl LentPhoto {
    pub(crate) fn new(item: Item, viewer: &Viewer) -> Self {
        let picture = blake3::hash(item.blob.as_deref().unwrap_or_default()).to_hex()[..16].to_owned();
        let file = item.show(viewer);
        Self {
            id: file.id,
            is_video: file.kind == FileKind::Video,
            name: file.name,
            mime: file.mime,
            size: file.size,
            width: file.width,
            height: file.height,
            seconds: file.seconds,
            taken_at: file.taken_at,
            added_at: file.added_at,
            glimpse: file.glimpse,
            has_preview: file.has_preview,
            moves: file.moves,
            picture,
        }
    }

    /// Nothing from another home is believed without a look at it.
    pub(crate) fn checked(mut self) -> Self {
        const LONGEST_SIDE: u32 = 1 << 17;
        const LONGEST_GLIMPSE: usize = 64;
        self.name = clean_file_name(&self.name).unwrap_or_else(|_| "Photo".into());
        let kind = if self.is_video { FileKind::Video } else { FileKind::Photo };
        if hub_media::kind(&self.mime, "").0 != kind {
            self.mime = "application/octet-stream".into();
        }
        self.size = self.size.min(i64::MAX as u64);
        self.width = self.width.filter(|width| (1..LONGEST_SIDE).contains(width));
        self.height = self.height.filter(|height| (1..LONGEST_SIDE).contains(height));
        self.seconds = self.seconds.filter(|seconds| seconds.is_finite() && *seconds >= 0.);
        self.glimpse = self.glimpse.filter(|glimpse| glimpse.0.len() <= LONGEST_GLIMPSE);
        self.picture.retain(|c| c.is_ascii_alphanumeric());
        self.picture.truncate(32);
        self
    }

    pub(crate) fn show(self, id: Uuid, home: HomeOf) -> File {
        File {
            id,
            home: Some(home),
            space: Space::Household,
            parent: None,
            kind: if self.is_video { FileKind::Video } else { FileKind::Photo },
            name: self.name,
            mime: self.mime,
            size: self.size,
            width: self.width,
            height: self.height,
            seconds: self.seconds,
            taken_at: self.taken_at,
            place: None,
            location: String::new(),
            has_preview: self.has_preview,
            glimpse: self.glimpse,
            inside: None,
            keep_out_of_photos: false,
            moves: self.moves,
            motion: None,
            within: None,
            uploaded_by: Uuid::nil(),
            added_at: self.added_at,
            trashed_at: None,
        }
    }
}

/// Which part of a photo somebody wants.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Want {
    Content,
    Motion,
    Preview(PreviewSize),
}

/// Where something is that belongs to another home.
#[derive(sqlx::FromRow)]
struct Away {
    home: Uuid,
    /// The album or set.
    album: Uuid,
    theirs: Uuid,
    about: Json<LentPhoto>,
}

// What this home gives

impl Files {
    /// Lets another home see an album. Only people who see it themselves can do that.
    pub async fn share_album(&self, viewer: &Viewer, album: Uuid, home: Uuid) -> Result<()> {
        let audience = self.album_audience(viewer, album).await?;
        let name: String =
            sqlx::query_scalar("select name from albums where id = $1").bind(album).fetch_one(&self.0.pool).await?;
        let is_open = viewer.space(audience) == Space::Household;
        let share = Share {
            area: AREA,
            item: &album.to_string(),
            label: &name,
            by: viewer.user,
            is_open,
            access: Access::Read,
        };
        Ok(self.0.homes.share(home, share).await?)
    }

    pub async fn stop_sharing_album(&self, viewer: &Viewer, album: Uuid, home: Uuid) -> Result<()> {
        self.album_audience(viewer, album).await?;
        Ok(self.0.homes.stop_sharing(home, AREA, &album.to_string()).await?)
    }

    /// The albums a home may see.
    pub(crate) async fn lent(&self, home: Uuid) -> Result<Vec<Lent>> {
        let shared = self.0.homes.shared(home, AREA).await?;
        let shared: Vec<Uuid> = shared.iter().filter_map(|id| id.parse().ok()).collect();
        if shared.is_empty() {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_as(
            "select a.id, a.name, md5(coalesce(string_agg(
                        concat_ws(' ', i.id, i.blob, i.name, i.kind, i.taken_at, i.motion, p.source is not null),
                        ',' order by i.id) filter (where i.id is not null), '')) as version
             from albums a left join album_items ai on ai.album = a.id
             left join items i on i.id = ai.item and i.trashed_at is null and (i.stack is null or i.stack = i.id
                 or not exists (select from album_items best where best.album = a.id and best.item = i.stack))
             left join previews p on p.source = i.blob and p.size = 'small'
             where a.id = any($1) group by a.id order by a.id",
        )
        .bind(shared)
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Somebody who sees what is in the audience of an album or set that this home may see, and nothing else.
    async fn guest(&self, home: Uuid, album: Uuid) -> Result<Viewer> {
        let found: Option<(Uuid, String)> = sqlx::query_as(
            "select audience, $2 from albums where id = $1
             union all select a.id, s.area from sets s, audiences a where s.id = $1 and a.owner is null",
        )
        .bind(album)
        .bind(AREA)
        .fetch_optional(&self.0.pool)
        .await?;
        let (audience, area) = found.ok_or(FilesError::NotFound)?;
        if !self.0.homes.may(home, &area, &album.to_string()).await? {
            return Err(FilesError::NotFound);
        }
        Ok(Viewer::guest(audience))
    }

    pub(crate) async fn lent_photos(&self, home: Uuid, album: Uuid, after: i64) -> Result<Vec<LentPhoto>> {
        let guest = self.guest(home, album).await?;
        let items = self.items_of_album(&guest, album, after).await?;
        Ok(items.into_iter().map(|item| LentPhoto::new(item, &guest)).collect())
    }

    /// A photo in an album or set that a home may see, and who may look at it.
    pub(crate) async fn lent_photo(&self, home: Uuid, album: Uuid, photo: Uuid) -> Result<(Viewer, File)> {
        let guest = self.guest(home, album).await?;
        let item: Option<Item> = sqlx::query_as(items!(
            "where i.id = $2 and i.audience = $3 and i.trashed_at is null
               and (exists (select from album_items where album = $1 and item = i.id)
                    or exists (select from set_items where set_id = $1 and item = i.id))"
        ))
        .bind(album)
        .bind(photo)
        .bind(guest.audience(Space::Household))
        .fetch_optional(&self.0.pool)
        .await?;
        Ok((guest, item.ok_or(FilesError::NotFound)?.show(&guest)))
    }

    /// Part of the content of a file, without where it was taken.
    pub(crate) async fn unplaced(&self, viewer: &Viewer, id: Uuid, range: Range<u64>) -> Result<ByteStream> {
        let blob = self.item(viewer, id).await?.blob.ok_or(FilesError::NotFound)?;
        let Some(blots) = self.blots(viewer, &blob).await? else {
            return Err(FilesError::NotAllowed(
                "Other homes only get a small version, because this format may include the location",
            ));
        };
        let mut at = range.start;
        let content = self.content(viewer, id, range, None).await?;
        Ok(Box::pin(content.map_ok(move |bytes| {
            let from = at;
            at += bytes.len() as u64;
            if !blots.iter().any(|blot| blot.from < at && blot.from + blot.len > from) {
                return bytes;
            }
            let mut piece = bytes.to_vec();
            hub_media::blot(&mut piece, from, &blots);
            piece.into()
        })))
    }

    async fn blots(&self, viewer: &Viewer, blob: &[u8]) -> Result<Option<Vec<Blot>>> {
        let known: Option<Option<Vec<i64>>> = sqlx::query_scalar("select blots from blots where blob = $1")
            .bind(blob)
            .fetch_optional(&self.0.pool)
            .await?;
        if let Some(known) = known {
            return Ok(known.map(|numbers| numbers.as_chunks::<3>().0.iter().map(read_blot).collect()));
        }
        let (audience, len): (Uuid, i64) =
            sqlx::query_as("select audience, len from blobs where id = $1").bind(blob).fetch_one(&self.0.pool).await?;
        debug_assert_eq!(audience, viewer.audience(Space::Household));
        let reader = BlobReader::new(self.clone(), blob_id(blob)?, self.key(audience).await?, len as u64);
        let found = match tokio::task::spawn_blocking(move || hub_media::blots(reader)).await {
            Ok(Ok(found)) => found,
            // It may work the next time.
            Ok(Err(hub_media::MediaError::Io(error))) => return Err(hub_blobs::Error::Io(error).into()),
            Ok(Err(_)) | Err(_) => None,
        };
        let numbers: Option<Vec<i64>> = found.as_ref().map(|blots| blots.iter().flat_map(write_blot).collect());
        sqlx::query("insert into blots (blob, blots) values ($1, $2) on conflict do nothing")
            .bind(blob)
            .bind(numbers)
            .execute(&self.0.pool)
            .await?;
        Ok(found)
    }

    /// Tells other homes when an album they may see is another one, for as long as the hub runs.
    pub(crate) async fn tell_homes(&self) {
        /// While photos arrive there is news all the time.
        const PAUSE: Duration = Duration::from_secs(1);
        let mut told: HashMap<Uuid, Vec<Lent>> = HashMap::new();
        loop {
            for home in self.0.homes.connected() {
                let now = match self.lent(home.id).await {
                    Ok(now) => now,
                    Err(error) => {
                        tracing::debug!(%error, "cannot tell what another home may see");
                        continue;
                    }
                };
                self.forget_shares(home.id, &now).await;
                if told.get(&home.id).map_or(&[][..], Vec::as_slice) != now {
                    self.0.homes.tell(home.id, AREA);
                    told.insert(home.id, now);
                }
            }
            self.0.lent_changed.notified().await;
            tokio::time::sleep(PAUSE).await;
        }
    }

    /// People take back what they shared by its name, and an album that is gone is not shared any more.
    async fn forget_shares(&self, home: Uuid, there: &[Lent]) {
        let update = async {
            for album in self.0.homes.shared(home, AREA).await? {
                match there.iter().find(|lent| lent.id.to_string() == album) {
                    Some(lent) => self.0.homes.rename_share(AREA, &album, &lent.name).await?,
                    None => {
                        // Only if it is really gone. It could have been shared just now.
                        let id = album.parse().unwrap_or_default();
                        let exists: bool = sqlx::query_scalar("select exists (select from albums where id = $1)")
                            .bind::<Uuid>(id)
                            .fetch_one(&self.0.pool)
                            .await?;
                        if !exists {
                            self.0.homes.stop_sharing_everywhere(AREA, &album).await?;
                        }
                    }
                }
            }
            Ok::<_, FilesError>(())
        };
        if let Err(error) = update.await {
            tracing::warn!(%error, "the list of what other homes may see is behind");
        }
    }
}

fn write_blot(blot: &Blot) -> [i64; 3] {
    let ink = match blot.with {
        Ink::Nothing => 0,
        Ink::Spaces => 1,
        Ink::Free => 2,
    };
    [blot.from as i64, blot.len as i64, ink]
}

fn read_blot(&[from, len, ink]: &[i64; 3]) -> Blot {
    let with = match ink {
        1 => Ink::Spaces,
        2 => Ink::Free,
        _ => Ink::Nothing,
    };
    Blot { from: from as u64, len: len as u64, with }
}

// What other homes give to this one

impl Files {
    /// Keeps the lists of what other homes share up to date, for as long as the hub runs.
    pub(crate) async fn hear_from_homes(&self) {
        let mut news = self.0.homes.news();
        if let Err(error) = self.forget_homes().await {
            tracing::warn!(%error, "albums of homes that are gone are still here");
        }
        let mut homes: Vec<Uuid> = self.0.homes.connected().iter().map(|home| home.id).collect();
        loop {
            for home in homes.drain(..).filter(|home| self.0.homes.is_here(*home)) {
                let files = self.clone();
                self.0.homes.learn(home, AREA, move || {
                    let files = files.clone();
                    async move { files.learn_albums(home).await }
                });
            }
            match news.recv().await {
                Ok(HomeNews::Came(home)) => homes.push(home),
                Ok(HomeNews::Changed(home, topic)) if topic == AREA => homes.push(home),
                Ok(HomeNews::Changed(..) | HomeNews::Shared(_) | HomeNews::Went(_)) => {}
                Ok(HomeNews::Ended(_)) => {
                    if let Err(error) = self.forget_homes().await {
                        tracing::warn!(%error, "albums of a home that is gone are still here");
                    }
                }
                Err(RecvError::Lagged(_)) => homes = self.0.homes.connected().iter().map(|home| home.id).collect(),
                Err(RecvError::Closed) => return,
            }
        }
    }

    async fn forget_homes(&self) -> Result<()> {
        let connected: Vec<Uuid> = self.0.homes.connected().iter().map(|home| home.id).collect();
        sqlx::query("delete from albums_elsewhere where home <> all($1)").bind(connected).execute(&self.0.pool).await?;
        Ok(())
    }

    async fn learn_albums(&self, home: Uuid) -> Result<()> {
        let mut lent: Vec<Lent> = self.0.homes.get(home, "/albums").await?;
        lent.truncate(MOST_ALBUMS);
        let theirs: Vec<Uuid> = lent.iter().map(|album| album.id).collect();
        sqlx::query("delete from albums_elsewhere where home = $1 and area = $3 and theirs <> all($2)")
            .bind(home)
            .bind(theirs)
            .bind(AREA)
            .execute(&self.0.pool)
            .await?;
        for album in lent {
            let name = clean_name(&album.name).unwrap_or_else(|_| "Album".into());
            let known: Option<(String, String)> = sqlx::query_as(
                "select name, version from albums_elsewhere where home = $1 and theirs = $2 and area = $3",
            )
            .bind(home)
            .bind(album.id)
            .bind(AREA)
            .fetch_optional(&self.0.pool)
            .await?;
            if known.is_some_and(|known| known == (name.clone(), album.version.clone())) {
                continue;
            }
            let mut photos: Vec<LentPhoto> = Vec::new();
            while photos.len() < MOST_PHOTOS {
                let path = format!("/albums/{}?after={}", album.id, photos.len());
                let page: Vec<LentPhoto> = self.0.homes.get(home, &path).await?;
                let is_last = page.len() < PAGE as usize;
                photos.extend(page.into_iter().map(LentPhoto::checked));
                if is_last {
                    break;
                }
            }
            // The list can move while it is read.
            let mut seen = std::collections::HashSet::new();
            photos.retain(|photo| seen.insert(photo.id));
            self.keep_album(home, AREA, &album, &name, photos).await?;
        }
        Ok(())
    }

    pub(crate) async fn keep_album(
        &self,
        home: Uuid,
        area: &str,
        album: &Lent,
        name: &str,
        photos: Vec<LentPhoto>,
    ) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        let id: Uuid = sqlx::query_scalar(
            "insert into albums_elsewhere (home, theirs, name, version, area) values ($1, $2, $3, $4, $5)
             on conflict (home, area, theirs) do update set name = excluded.name, version = excluded.version returning id",
        )
        .bind(home)
        .bind(album.id)
        .bind(name)
        .bind(&album.version)
        .bind(area)
        .fetch_one(&mut *tx)
        .await?;
        let theirs: Vec<Uuid> = photos.iter().map(|photo| photo.id).collect();
        // Apps keep what a photo looks like by its id, so another picture gets another id.
        sqlx::query(
            "delete from items_elsewhere e where album = $1 and not exists (
                 select from unnest($2::uuid[], $3::text[]) now (theirs, picture)
                 where now.theirs = e.theirs and now.picture = e.about ->> 'picture')",
        )
        .bind(id)
        .bind(&theirs)
        .bind(photos.iter().map(|photo| photo.picture.as_str()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "insert into items_elsewhere (album, theirs, place, about)
             select $1, theirs, place, about
             from unnest($2::uuid[], $3::jsonb[]) with ordinality as now (theirs, about, place)
             on conflict (album, theirs) do update set place = excluded.place, about = excluded.about",
        )
        .bind(id)
        .bind(&theirs)
        .bind(photos.into_iter().map(Json).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) fn home_of(&self, home: Uuid) -> Option<HomeOf> {
        let homes = self.0.homes.connected();
        homes.into_iter().find(|known| known.id == home).map(|known| HomeOf { id: known.id, name: known.name })
    }

    /// Albums of other homes. Everybody at home sees them.
    pub async fn albums_elsewhere(&self) -> Result<Vec<Album>> {
        type Row = (Uuid, Uuid, String, i64, Option<Uuid>, Option<Json<LentPhoto>>);
        let rows: Vec<Row> = sqlx::query_as(
            "select a.id, a.home, a.name, (select count(*) from items_elsewhere where album = a.id), i.id, i.about
             from albums_elsewhere a left join lateral (
                 select id, about from items_elsewhere where album = a.id order by place desc limit 1
             ) i on true where a.area = $1 order by i.about ->> 'taken_at' desc nulls first, a.id",
        )
        .bind(AREA)
        .fetch_all(&self.0.pool)
        .await?;
        let show = |(id, home, name, count, cover, about): Row| {
            let home = self.home_of(home)?;
            let front = cover.zip(about).and_then(|(cover, about)| WallPhoto::of(&about.0.show(cover, home.clone())));
            Some(Album { id, home: Some(home), space: Space::Household, name, count: count as u64, cover, front })
        };
        Ok(rows.into_iter().filter_map(show).collect())
    }

    pub(crate) async fn album_elsewhere(&self, album: Uuid, after: i64) -> Result<Vec<File>> {
        let home: Option<Uuid> = sqlx::query_scalar("select home from albums_elsewhere where id = $1")
            .bind(album)
            .fetch_optional(&self.0.pool)
            .await?;
        let home = home.and_then(|home| self.home_of(home)).ok_or(FilesError::NotFound)?;
        let rows: Vec<(Uuid, Json<LentPhoto>)> =
            sqlx::query_as("select id, about from items_elsewhere where album = $1 order by place limit $2 offset $3")
                .bind(album)
                .bind(PAGE)
                .bind(after.max(0))
                .fetch_all(&self.0.pool)
                .await?;
        Ok(rows.into_iter().map(|(id, Json(photo))| photo.show(id, home.clone())).collect())
    }

    async fn away(&self, id: Uuid) -> Result<Away> {
        sqlx::query_as(
            "select a.home, a.theirs as album, i.theirs, i.about
             from items_elsewhere i join albums_elsewhere a on a.id = i.album where i.id = $1",
        )
        .bind(id)
        .fetch_optional(&self.0.pool)
        .await?
        .ok_or(FilesError::NotFound)
    }

    /// The home that something belongs to, and what it is called there.
    pub(crate) async fn where_away(&self, id: Uuid) -> Result<(Uuid, Uuid)> {
        self.away(id).await.map(|away| (away.home, away.theirs))
    }

    pub(crate) async fn file_elsewhere(&self, id: Uuid) -> Result<File> {
        let away = self.away(id).await?;
        let home = self.home_of(away.home).ok_or(FilesError::NotFound)?;
        Ok(away.about.0.show(id, home))
    }

    /// Asks the other home for a photo and passes on what it sends.
    pub(crate) async fn fetch(&self, id: Uuid, want: Want, headers: &HeaderMap) -> Result<Response> {
        let Away { home, album, theirs, about } = self.away(id).await?;
        let what = match want {
            Want::Content => "content",
            Want::Motion => "motion",
            Want::Preview(PreviewSize::Small) => "preview/small",
            Want::Preview(PreviewSize::Large) => "preview/large",
            Want::Preview(PreviewSize::Screen) => "preview/screen",
        };
        let mut request = Request::get(format!("/albums/{album}/files/{theirs}/{what}"));
        if let Some(range) = headers.get(header::RANGE) {
            request = request.header(header::RANGE, range);
        }
        let request = request.body(Body::empty()).map_err(|_| FilesError::NotFound)?;
        let answer = self.0.homes.ask(home, request).await?;
        let status = answer.status();
        match status {
            StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE => {}
            StatusCode::NOT_FOUND => return Err(FilesError::NotFound),
            StatusCode::FORBIDDEN => {
                return Err(FilesError::NotAllowed(
                    "The other home only shares a small version, because the original may include the location",
                ));
            }
            _ => return Err(HomesError::Nonsense.into()),
        }
        // What kind of file it is was checked already. The other home does not get to say anything else.
        let mime = match want {
            Want::Content => HeaderValue::from_str(&about.mime).ok(),
            Want::Motion => Some(HeaderValue::from_static("video/mp4")),
            Want::Preview(_) => Some(HeaderValue::from_static("image/jpeg")),
        };
        let (parts, body) = answer.into_parts();
        let mut response = Response::new(body);
        *response.status_mut() = status;
        let headers = response.headers_mut();
        for name in [header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ACCEPT_RANGES] {
            if let Some(value) = parts.headers.get(&name) {
                headers.insert(name, value.clone());
            }
        }
        headers.insert(header::CONTENT_TYPE, mime.unwrap_or(HeaderValue::from_static("application/octet-stream")));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
        Ok(response)
    }

    /// Puts a photo of another home among those of this one, where it stays even if they stop sharing it.
    pub(crate) async fn copy_from_elsewhere(&self, viewer: &Viewer, id: Uuid, to: Destination) -> Result<File> {
        let viewer = &viewer.handing_on();
        let about = self.away(id).await?.about.0;
        let answer = self.fetch(id, Want::Content, &HeaderMap::new()).await?;
        let upload = NewUpload {
            space: to.space,
            parent: to.parent,
            name: about.name,
            mime: about.mime,
            size: about.size,
            content: Vec::new().into(),
            modified_at: Some(about.taken_at),
            replaces: None,
            history: None,
        };
        let (upload, _) = self.open_upload(viewer, upload).await?;
        let arrived = self.receive(viewer, upload, 0, answer.into_body().into_data_stream()).await;
        let kept = match arrived {
            Ok(size) if size == about.size => self.finish_upload(viewer, upload).await,
            Ok(_) => Err(HomesError::Nonsense.into()),
            Err(error) => Err(error),
        };
        if kept.is_err() {
            let _ = self.cancel_upload(viewer, upload).await;
        }
        kept
    }
}
