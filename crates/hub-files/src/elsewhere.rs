//! Albums, folders and files that other homes share with this one, and other sets of photos such as those in posts.
//!
//! They stay where they are. This home only knows what there is and asks for each file when somebody looks at it. It keeps
//! nothing but the previews that somebody has looked at, for a while (see [`kept`](super::kept)). If the other home allows
//! it, changes go there too. What they see of this home is in [`lending`](super::lending).

use std::collections::HashSet;

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use futures::{FutureExt, TryStreamExt, future::BoxFuture};
use hub_homes::{Got, HomeNews, Homes, HomesError};
use hub_live::To;
use hub_protocol::{
    Album, Audience, ChangeFile, Destination, File, FileKind, FolderPlace, HomeOf, NewFolder, NewUpload, PreviewSize,
    ProblemCode, SameName, WallPhoto, clean_name,
    homes::{ALBUMS, Access, FILES},
};
use jiff::Timestamp;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, PAGE, clean_file_name, kind_name},
    lending::{LentChange, LentFolder, LentUpload, MAY_SAY_WHERE, content_of},
};

/// What one home can make another one remember.
const MOST_ALBUMS: usize = 5000;
const MOST_PHOTOS: usize = 100_000;

/// How far folders are followed into each other. Nobody has that many, but another hub could say so.
const DEEPEST: u32 = 100;

/// An album, as other homes hear of it.
#[derive(Debug, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct Lent {
    pub id: Uuid,
    pub name: String,
    /// Another one whenever something in it is another one.
    pub version: String,
}

/// A photo, video, folder or any other file, as other homes hear of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LentPhoto {
    pub(crate) id: Uuid,
    #[serde(default = "anything")]
    kind: FileKind,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime: String,
    #[serde(default)]
    size: u64,
    width: Option<u32>,
    height: Option<u32>,
    seconds: Option<f32>,
    taken_at: Timestamp,
    added_at: Timestamp,
    glimpse: Option<hub_protocol::Bytes>,
    #[serde(default)]
    has_preview: bool,
    #[serde(default)]
    moves: bool,
    /// How many things are in a folder.
    #[serde(default)]
    inside: Option<u64>,
    /// Another one whenever the picture is another one.
    #[serde(default)]
    picture: String,
    /// Whether it stands for the album. If no photo does, it is the newest one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) is_cover: bool,
}

/// What kind of file something is that this version does not know.
fn anything() -> FileKind {
    FileKind::File
}

impl LentPhoto {
    pub(crate) fn new(item: Item, viewer: &Viewer) -> Self {
        let picture = blake3::hash(item.blob.as_deref().unwrap_or_default()).to_hex()[..16].to_owned();
        let file = item.show(viewer);
        Self {
            id: file.id,
            kind: file.kind,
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
            inside: file.inside,
            picture,
            is_cover: false,
        }
    }

    /// Nothing from another home is believed without a look at it.
    pub(crate) fn checked(mut self) -> Self {
        const LONGEST_SIDE: u32 = 1 << 17;
        const LONGEST_GLIMPSE: usize = 64;
        self.name = clean_file_name(&self.name).unwrap_or_else(|_| "Untitled".into());
        if !matches!(self.kind, FileKind::Folder | FileKind::Photo | FileKind::Video) {
            self.kind = FileKind::File;
        }
        if self.kind == FileKind::Folder {
            (self.mime, self.size) = (String::new(), 0);
        } else if hub_media::kind(&self.mime, "").0 != self.kind || HeaderValue::from_str(&self.mime).is_err() {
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

    pub(crate) fn show(self, id: Uuid, parent: Option<Uuid>, home: HomeOf) -> File {
        File {
            id,
            home: Some(home),
            space: Audience::Home,
            parent,
            kind: self.kind,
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
            inside: self.inside,
            keep_out_of_photos: false,
            moves: self.moves,
            motion: None,
            within: None,
            about: String::new(),
            unsorted: false,
            uploaded_by: Uuid::nil(),
            added_at: self.added_at,
            trashed_at: None,
            became: None,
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
    id: Uuid,
    parent: Option<Uuid>,
    /// What this hub calls the album, set or folder that they share.
    share: Uuid,
    home: Uuid,
    area: String,
    /// What they call that.
    album: Uuid,
    theirs: Uuid,
    about: Json<LentPhoto>,
    can_edit: bool,
}

/// `select` for [`Away`], to be continued with a condition on `i` or `a`.
macro_rules! away {
    ($rest:literal) => {
        concat!(
            "select i.id, i.parent, a.id as share, a.home, a.area, a.theirs as album, i.theirs, i.about, a.can_edit
             from items_elsewhere i join albums_elsewhere a on a.id = i.album ",
            $rest
        )
    };
}

const ONLY_LOOK: FilesError =
    FilesError::NotAllowed("You can only view this. The home it belongs to can let you edit it");
const ONLY_THEY: FilesError = FilesError::NotAllowed("Only the home it belongs to can do this");

impl Files {
    /// Keeps the lists of what other homes share up to date, for as long as the hub runs.
    pub(crate) async fn hear_from_homes(&self) {
        const AREAS: [&str; 2] = [ALBUMS, FILES];
        let mut news = self.0.homes.news();
        if let Err(error) = self.forget_homes().await {
            tracing::warn!(%error, "files of homes that are gone are still here");
        }
        let everywhere = || {
            let homes = self.0.homes.connected().into_iter();
            homes.flat_map(|home| AREAS.map(|area| (home.id, area))).collect::<Vec<_>>()
        };
        let mut behind = everywhere();
        loop {
            for (home, area) in behind.drain(..).filter(|(home, _)| self.0.homes.is_here(*home)) {
                let files = self.clone();
                self.0.homes.learn(home, area, move || {
                    let files = files.clone();
                    async move {
                        if area == ALBUMS { files.learn_albums(home).await } else { files.learn_folders(home).await }
                    }
                });
            }
            match news.recv().await {
                Ok(HomeNews::Came(home) | HomeNews::Shared(home)) => {
                    // What is not shared any more goes away, whether they are here or not.
                    for area in AREAS {
                        if let Err(error) = self.got(home, area).await {
                            tracing::warn!(%error, "files that are not shared any more are still here");
                        }
                        behind.push((home, area));
                    }
                }
                Ok(HomeNews::Changed(home, topic)) => {
                    behind.extend(AREAS.iter().filter(|area| **area == topic).map(|area| (home, *area)));
                }
                Ok(HomeNews::Went(_)) => {}
                Ok(HomeNews::Ended(_)) => {
                    if let Err(error) = self.forget_homes().await {
                        tracing::warn!(%error, "files of a home that is gone are still here");
                    }
                }
                Err(RecvError::Lagged(_)) => behind = everywhere(),
                Err(RecvError::Closed) => return,
            }
        }
    }

    async fn forget_homes(&self) -> Result<()> {
        let connected: Vec<Uuid> = self.0.homes.connected().iter().map(|home| home.id).collect();
        sqlx::query("delete from albums_elsewhere where home <> all($1)").bind(connected).execute(&self.0.pool).await?;
        self.0.shared_otherwise.notify_one();
        Ok(())
    }

    /// What a home shares of one area. Whatever else of it was here is forgotten.
    async fn got(&self, home: Uuid, area: &str) -> Result<Vec<Got>> {
        let mut got = self.0.homes.got(area).await?;
        got.retain(|got| got.home == home && !got.hidden);
        let gone = sqlx::query("delete from albums_elsewhere where home = $1 and area = $2 and id <> all($3)")
            .bind(home)
            .bind(area)
            .bind(got.iter().map(|got| got.id).collect::<Vec<_>>())
            .execute(&self.0.pool)
            .await?;
        if gone.rows_affected() > 0 {
            self.0.shared_otherwise.notify_one();
            if area == FILES {
                self.0.live.tell(To::Everyone, "files");
            }
        }
        Ok(got)
    }

    async fn learn_albums(&self, home: Uuid) -> Result<()> {
        let got = self.got(home, ALBUMS).await?;
        if got.is_empty() {
            return Ok(());
        }
        let lent: Vec<Lent> = self.0.homes.list(home, "/albums", MOST_ALBUMS).await?;
        for got in got {
            let Some(album) = lent.iter().find(|album| album.id.to_string() == got.item) else { continue };
            let name = clean_name(&album.name).unwrap_or_else(|_| "Album".into());
            let can_edit = got.access() == Access::Edit;
            let version = self.0.homes.as_read_here(&album.version);
            let known: Option<(String, String, bool)> =
                sqlx::query_as("select name, version, can_edit from albums_elsewhere where id = $1")
                    .bind(got.id)
                    .fetch_optional(&self.0.pool)
                    .await?;
            if known.is_some_and(|known| known == (name.clone(), version.clone(), can_edit)) {
                continue;
            }
            let photos = self.photos_there(home, &format!("/lent/{}", album.id), []).await?;
            let theirs = Theirs { id: got.id, home, area: ALBUMS, theirs: album.id, name: &name, can_edit };
            self.keep_album(theirs, &version, photos).await?;
        }
        Ok(())
    }

    /// Everything on a list of another home, each of them once. `without` are ids that cannot be on it.
    async fn photos_there<const N: usize>(&self, home: Uuid, path: &str, without: [Uuid; N]) -> Result<Vec<LentPhoto>> {
        let there: Vec<LentPhoto> = self.0.homes.list(home, path, MOST_PHOTOS).await?;
        // The list can move while it is read.
        let mut seen = HashSet::from(without);
        Ok(there.into_iter().filter(|photo| seen.insert(photo.id)).map(LentPhoto::checked).collect())
    }

    /// Shared folders and files themselves. What is in a folder is asked when somebody opens it.
    async fn learn_folders(&self, home: Uuid) -> Result<()> {
        for got in self.got(home, FILES).await? {
            let Ok(theirs) = got.item.parse::<Uuid>() else { continue };
            let about: LentPhoto = match self.0.homes.get(home, &format!("/lent/{theirs}/files/{theirs}")).await {
                Ok(about) => LentPhoto::checked(about),
                // It was shared a moment ago, and there is news of that on its way.
                Err(error) if error.is_final() => {
                    tracing::debug!(%error, "a file of another home is not there");
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let mut tx = self.0.pool.begin().await?;
            let can_edit = got.access() == Access::Edit;
            let share = Theirs { id: got.id, home, area: FILES, theirs, name: &about.name, can_edit };
            keep_share(&mut tx, share, "").await?;
            sqlx::query(
                "insert into items_elsewhere (id, album, theirs, place, about) values ($1, $1, $2, 0, $3)
                 on conflict (id) do update set about = excluded.about",
            )
            .bind(got.id)
            .bind(theirs)
            .bind(Json(about))
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        // Whoever has one of these folders open asks again what is in it.
        self.0.live.tell(To::Everyone, "files");
        Ok(())
    }

    pub(crate) async fn keep_album(&self, share: Theirs<'_>, version: &str, photos: Vec<LentPhoto>) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        let id = keep_share(&mut tx, share, version).await?;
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
        self.0.shared_otherwise.notify_one();
        Ok(())
    }

    pub(crate) fn home_of(&self, home: Uuid) -> Option<HomeOf> {
        let homes = self.0.homes.connected();
        let known = homes.into_iter().find(|known| known.id == home)?;
        Some(HomeOf { id: known.id, name: known.name, can_edit: false })
    }

    /// Albums of other homes. Everybody at home sees them.
    pub async fn albums_elsewhere(&self) -> Result<Vec<Album>> {
        type Row = (Uuid, Uuid, bool, String, i64, Option<Uuid>, Option<Json<LentPhoto>>);
        let rows: Vec<Row> = sqlx::query_as(
            "select a.id, a.home, a.can_edit, a.name, (select count(*) from items_elsewhere where album = a.id), i.id, i.about
             from albums_elsewhere a left join lateral (
                 select id, about from items_elsewhere where album = a.id
                 order by about -> 'is_cover' = 'true' desc nulls last, place desc limit 1
             ) i on true where a.area = $1 order by i.about ->> 'taken_at' desc nulls first, a.id",
        )
        .bind(ALBUMS)
        .fetch_all(&self.0.pool)
        .await?;
        let show = |(id, home, can_edit, name, count, cover, about): Row| {
            let home = HomeOf { can_edit, ..self.home_of(home)? };
            let photo = cover.zip(about).map(|(cover, about)| about.0.show(cover, None, home.clone()));
            let front = photo.and_then(|photo| WallPhoto::of(&photo));
            Some(Album { id, home: Some(home), space: Audience::Home, name, count: count as u64, cover, front })
        };
        Ok(rows.into_iter().filter_map(show).collect())
    }

    pub(crate) async fn album_elsewhere(&self, album: Uuid, after: i64) -> Result<Vec<File>> {
        let is_there: bool = sqlx::query_scalar("select exists (select from albums_elsewhere where id = $1)")
            .bind(album)
            .fetch_one(&self.0.pool)
            .await?;
        if !is_there {
            return Err(FilesError::NotFound);
        }
        let photos: Vec<Away> = sqlx::query_as(away!("where a.id = $1 order by i.place limit $2 offset $3"))
            .bind(album)
            .bind(PAGE)
            .bind(after.max(0))
            .fetch_all(&self.0.pool)
            .await?;
        Ok(photos.into_iter().filter_map(|photo| self.show_away(photo)).collect())
    }

    /// The folders and files that other homes share, as they are at the top of the files here.
    pub(crate) async fn shared_with_us(&self) -> Result<Vec<File>> {
        let all: Vec<Away> =
            sqlx::query_as(away!("where i.id = a.id order by i.about ->> 'kind' <> 'folder', lower(a.name), i.id"))
                .fetch_all(&self.0.pool)
                .await?;
        Ok(all.into_iter().filter_map(|away| self.show_away(away)).collect())
    }

    /// Those of the shared folders, and of the folders in them, that somebody here has seen.
    pub(crate) async fn folders_elsewhere(&self) -> Result<Vec<FolderPlace>> {
        let all: Vec<Away> =
            sqlx::query_as(away!("where i.about ->> 'kind' = 'folder' order by i.id")).fetch_all(&self.0.pool).await?;
        let places = all.into_iter().filter_map(|away| self.show_away(away)).map(|folder| FolderPlace {
            id: folder.id,
            space: folder.space,
            parent: folder.parent,
            name: folder.name,
            home: folder.home,
        });
        Ok(places.collect())
    }

    /// What is in a folder of another home right now, or was the last time if they are away.
    pub(crate) async fn list_elsewhere(&self, folder: Uuid, after: i64) -> Result<Vec<File>> {
        let after = after.max(0);
        let away = self.away(folder).await?;
        if away.about.kind != FileKind::Folder {
            return Err(FilesError::NotFound);
        }
        // Whoever asks for the rest has just heard how it begins.
        if after == 0 && self.0.homes.is_here(away.home) {
            let path = format!("/lent/{}/files/{}/inside", away.album, away.theirs);
            match self.photos_there(away.home, &path, [away.theirs, away.album]).await {
                Ok(inside) => self.keep_inside(&away, inside).await?,
                Err(FilesError::Homes(HomesError::Answered(problem))) if problem.code == ProblemCode::NotFound => {
                    return Err(FilesError::NotFound);
                }
                Err(error) => tracing::debug!(%error, "a folder of another home is shown as it was the last time"),
            }
        }
        let inside: Vec<Away> = sqlx::query_as(away!("where i.parent = $1 order by i.place, i.id limit $2 offset $3"))
            .bind(folder)
            .bind(PAGE)
            .bind(after)
            .fetch_all(&self.0.pool)
            .await?;
        Ok(inside.into_iter().filter_map(|away| self.show_away(away)).collect())
    }

    /// Writes down what is in a folder.
    async fn keep_inside(&self, folder: &Away, inside: Vec<LentPhoto>) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        // Apps keep what a photo looks like by its id, so another picture gets another id.
        sqlx::query(
            "delete from items_elsewhere e
             where (parent = $1 and theirs <> all($2))
                or (album = $3 and about ->> 'kind' in ('photo', 'video') and exists (
                        select from unnest($2::uuid[], $4::text[]) now (theirs, picture)
                        where now.theirs = e.theirs and now.picture <> e.about ->> 'picture'))",
        )
        .bind(folder.id)
        .bind(inside.iter().map(|file| file.id).collect::<Vec<_>>())
        .bind(folder.share)
        .bind(inside.iter().map(|file| file.picture.as_str()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "insert into items_elsewhere (album, parent, theirs, place, about)
             select $1, $2, theirs, place - 1, about
             from unnest($3::uuid[], $4::jsonb[]) with ordinality as now (theirs, about, place)
             on conflict (album, theirs) do update
                 set parent = excluded.parent, place = excluded.place, about = excluded.about",
        )
        .bind(folder.share)
        .bind(folder.id)
        .bind(inside.iter().map(|file| file.id).collect::<Vec<_>>())
        .bind(inside.into_iter().map(Json).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    fn show_away(&self, away: Away) -> Option<File> {
        let home = HomeOf { can_edit: away.can_edit, ..self.home_of(away.home)? };
        Some(away.about.0.show(away.id, away.parent, home))
    }

    async fn away(&self, id: Uuid) -> Result<Away> {
        let away = sqlx::query_as(away!("where i.id = $1")).bind(id).fetch_optional(&self.0.pool).await?;
        away.ok_or(FilesError::NotFound)
    }

    // What changes there

    /// Something that people here may change.
    async fn away_to_edit(&self, id: Uuid) -> Result<Away> {
        let away = self.away(id).await?;
        if away.can_edit { Ok(away) } else { Err(ONLY_LOOK) }
    }

    /// Writes down what the other home says about something now.
    async fn keep_changed(&self, share: Uuid, parent: Option<Uuid>, about: LentPhoto) -> Result<File> {
        let about = about.checked();
        let id: Uuid = sqlx::query_scalar(
            "insert into items_elsewhere (album, parent, theirs, place, about) values ($1, $2, $3, 0, $4)
             on conflict (album, theirs) do update set parent = excluded.parent, about = excluded.about returning id",
        )
        .bind(share)
        .bind(parent)
        .bind(about.id)
        .bind(Json(about))
        .fetch_one(&self.0.pool)
        .await?;
        self.0.live.tell(To::Everyone, "files");
        self.file_elsewhere(id).await
    }

    pub(crate) async fn change_elsewhere(&self, id: Uuid, change: ChangeFile) -> Result<File> {
        let away = self.away_to_edit(id).await?;
        if away.id == away.share {
            return Err(ONLY_THEY);
        }
        let mut parent = away.parent;
        let mut theirs = None;
        if let Some(to) = change.move_to {
            let not_there = || FilesError::BadRequest("Files can't be moved between homes. Copy them instead".into());
            let folder = self.away(to.parent.ok_or_else(not_there)?).await.map_err(|_| not_there())?;
            if folder.share != away.share {
                return Err(not_there());
            }
            (parent, theirs) = (Some(folder.id), Some(folder.theirs));
        }
        let change = LentChange { name: change.name, parent: theirs };
        let path = format!("/lent/{}/files/{}", away.album, away.theirs);
        let about = self.0.homes.send(away.home, Method::PATCH, &path, &change).await?;
        self.changed_theirs(&away);
        self.keep_changed(away.share, parent, about).await
    }

    /// Something in a shared folder goes to the trash there. The folder itself only disappears here.
    pub(crate) async fn remove_elsewhere(&self, id: Uuid) -> Result<()> {
        let away = self.away(id).await?;
        if away.id == away.share {
            return Ok(self.0.homes.hide(away.share, true).await?);
        }
        if !away.can_edit {
            return Err(ONLY_LOOK);
        }
        let path = format!("/lent/{}/files/{}", away.album, away.theirs);
        self.0.homes.send::<()>(away.home, Method::DELETE, &path, &()).await?;
        self.changed_theirs(&away);
        sqlx::query("delete from items_elsewhere where id = $1").bind(id).execute(&self.0.pool).await?;
        self.0.live.tell(To::Everyone, "files");
        Ok(())
    }

    pub(crate) async fn create_folder_elsewhere(&self, parent: Uuid, folder: NewFolder) -> Result<File> {
        let away = self.away_to_edit(parent).await?;
        let new = LentFolder { parent: away.theirs, name: clean_file_name(&folder.name)? };
        let about = self.0.homes.post(away.home, &format!("/lent/{}/folders", away.album), &new).await?;
        self.changed_theirs(&away);
        self.keep_changed(away.share, Some(parent), about).await
    }

    /// The folder of that name in one that another home shares, which is made there if there is none.
    pub(crate) async fn folder_called_elsewhere(&self, parent: Uuid, folder: NewFolder) -> Result<File> {
        let there: Option<Uuid> = sqlx::query_scalar(
            "select id from items_elsewhere
             where parent = $1 and about ->> 'kind' = 'folder' and lower(about ->> 'name') = $2 order by id limit 1",
        )
        .bind(parent)
        .bind(clean_file_name(&folder.name)?.to_lowercase())
        .fetch_optional(&self.0.pool)
        .await?;
        match there {
            Some(there) => self.file_elsewhere(there).await,
            None => self.create_folder_elsewhere(parent, folder).await,
        }
    }

    /// Whether an upload is for another home, and if so, whether people here may do that.
    pub(crate) async fn goes_elsewhere(&self, new: &NewUpload) -> Result<bool> {
        let at = new.replaces.as_ref().map(|replaces| replaces.file).or(new.parent);
        match at {
            Some(at) => match self.away_to_edit(at).await {
                Err(FilesError::NotFound) => Ok(false),
                away => away.map(|_| true),
            },
            None => Ok(false),
        }
    }

    /// Hands a file that has arrived here on to the home it is for.
    pub(crate) async fn pass_upload_on(&self, new: NewUpload, file: std::path::PathBuf) -> Result<File> {
        let at = new.replaces.as_ref().map(|replaces| replaces.file).or(new.parent).ok_or(FilesError::NotFound)?;
        let away = self.away_to_edit(at).await?;
        let (kind, _) = hub_media::kind(&new.mime, &new.name);
        let (expected, path) = (new.content.0.clone(), file.clone());
        let checked = tokio::task::spawn_blocking(move || {
            let mut hasher = blake3::Hasher::new();
            hasher.update_reader(std::fs::File::open(&path)?)?;
            if !expected.is_empty() && hasher.finalize().as_bytes()[..] != expected[..] {
                return Ok(Err(FilesError::BadRequest("The checksum doesn't match".into())));
            }
            if !matches!(kind, FileKind::Photo | FileKind::Video) {
                return Ok(Ok(Vec::new()));
            }
            let blots = hub_media::blots(std::io::BufReader::new(std::fs::File::open(&path)?));
            Ok(blots.ok().flatten().ok_or(FilesError::NotAllowed(MAY_SAY_WHERE)))
        });
        let blots = checked.await?.map_err(|error: std::io::Error| hub_blobs::Error::Io(error))??;
        let content = tokio::fs::File::open(&file).await.map_err(hub_blobs::Error::Io)?;
        let mut from = 0;
        let content = tokio_util::io::ReaderStream::new(content).map_ok(move |bytes| {
            let mut piece = bytes.to_vec();
            hub_media::blot(&mut piece, from, &blots);
            from += piece.len() as u64;
            bytes::Bytes::from(piece)
        });
        let lent = LentUpload {
            parent: new.replaces.is_none().then_some(away.theirs),
            name: new.name,
            mime: new.mime,
            size: new.size,
            modified_at: new.modified_at,
            replaces: new.replaces.is_some().then_some(away.theirs),
            was: new.replaces.map(|replaces| replaces.content),
            same_name: new.same_name,
        };
        let about = self.hand_over((away.home, &away.area, away.album), lent, Body::from_stream(content)).await?;
        let parent = if away.about.kind == FileKind::Folder { Some(away.id) } else { away.parent };
        self.keep_changed(away.share, parent, about).await
    }

    /// Somebody here changed something in what another home shares.
    fn changed_theirs(&self, away: &Away) {
        self.0.homes.changed_theirs(away.home, &away.area, &away.album.to_string(), None);
    }

    async fn hand_over(
        &self,
        (home, area, thing): (Uuid, &str, Uuid),
        about: LentUpload,
        content: Body,
    ) -> Result<LentPhoto> {
        let kind = content_of(kind_name(hub_media::kind(&about.mime, &about.name).0));
        // In the address, because the body is the file.
        let about = serde_json::to_string(&about).expect("plain data");
        let request =
            Request::post(format!("/lent/{thing}/files?about={}", utf8_percent_encode(&about, NON_ALPHANUMERIC)))
                .body(content)
                .map_err(|_| FilesError::NotFound)?;
        let there = Homes::read(self.0.homes.hand_over(home, request).await?).await?;
        self.0.homes.changed_theirs(home, area, &thing.to_string(), Some(kind));
        Ok(there)
    }

    /// Copies something from here, with everything in it, into a folder of another home.
    pub(crate) fn copy_to_elsewhere<'a>(
        &'a self,
        viewer: &'a Viewer,
        item: Item,
        folder: Uuid,
    ) -> BoxFuture<'a, Result<File>> {
        async move {
            let away = self.away_to_edit(folder).await?;
            if item.kind == "folder" {
                let new = NewFolder {
                    space: Audience::Home,
                    parent: Some(folder),
                    name: item.name,
                    keep_out_of_photos: false,
                };
                let made = self.create_folder_elsewhere(folder, new).await?;
                let mut after = 0;
                loop {
                    let page = self.items_in(viewer, viewer.space(item.audience), Some(item.id), after).await?;
                    let count = page.len() as i64;
                    for item in page {
                        self.copy_to_elsewhere(viewer, item, made.id).await?;
                    }
                    if count < PAGE {
                        return self.file_elsewhere(made.id).await;
                    }
                    after += count;
                }
            }
            let about = self.give(viewer, (away.home, &away.area, away.album), Some(away.theirs), &item).await?;
            self.keep_changed(away.share, Some(folder), about).await
        }
        .boxed()
    }

    /// Sends a file from here, without where it was taken.
    async fn give(
        &self,
        viewer: &Viewer,
        to: (Uuid, &str, Uuid),
        parent: Option<Uuid>,
        item: &Item,
    ) -> Result<LentPhoto> {
        let size = item.len.unwrap_or_default() as u64;
        let content = match item.kind.as_str() {
            "photo" | "video" => self.unplaced(viewer, item.id, 0..size).await?,
            _ => self.content(viewer, item.id, 0..size, None).await?,
        };
        let about = LentUpload {
            parent,
            name: item.name.clone(),
            mime: item.mime.clone(),
            size,
            modified_at: Some(item.taken_at.to_jiff()),
            replaces: None,
            was: None,
            // An album can have several of the same name.
            same_name: if parent.is_some() { SameName::Number } else { SameName::Both },
        };
        self.hand_over(to, about, Body::from_stream(content)).await
    }

    /// An album of another home, and whether people here may add to it.
    async fn album_away(&self, album: Uuid) -> Result<(Uuid, Uuid)> {
        let found: Option<(Uuid, Uuid, bool)> =
            sqlx::query_as("select home, theirs, can_edit from albums_elsewhere where id = $1 and area = $2")
                .bind(album)
                .bind(ALBUMS)
                .fetch_optional(&self.0.pool)
                .await?;
        match found.ok_or(FilesError::NotFound)? {
            (home, theirs, true) => Ok((home, theirs)),
            _ => Err(ONLY_LOOK),
        }
    }

    /// Adds a photo from here to an album of another home, which keeps a copy of its own.
    pub(crate) async fn add_to_album_elsewhere(&self, viewer: &Viewer, album: Uuid, item: &Item) -> Result<()> {
        let (home, theirs) = self.album_away(album).await?;
        self.give(viewer, (home, ALBUMS, theirs), None, item).await?;
        // They say so too, but whoever did this should see it at once.
        self.0.homes.learn(home, ALBUMS, {
            let files = self.clone();
            move || {
                let files = files.clone();
                async move { files.learn_albums(home).await }
            }
        });
        Ok(())
    }

    pub(crate) async fn remove_from_album_elsewhere(&self, album: Uuid, photo: Uuid) -> Result<()> {
        let (home, theirs) = self.album_away(album).await?;
        let away = self.away(photo).await?;
        if away.share != album {
            return Err(FilesError::NotFound);
        }
        let path = format!("/lent/{theirs}/files/{}", away.theirs);
        self.0.homes.send::<()>(home, Method::DELETE, &path, &()).await?;
        self.0.homes.changed_theirs(home, ALBUMS, &theirs.to_string(), None);
        sqlx::query("delete from items_elsewhere where id = $1").bind(photo).execute(&self.0.pool).await?;
        self.0.live.tell(To::Everyone, "albums");
        Ok(())
    }

    /// Takes an album of another home off the pages here.
    pub(crate) async fn hide_album(&self, album: Uuid) -> Result<()> {
        let is_there: bool =
            sqlx::query_scalar("select exists (select from albums_elsewhere where id = $1 and area = $2)")
                .bind(album)
                .bind(ALBUMS)
                .fetch_one(&self.0.pool)
                .await?;
        if is_there { Ok(self.0.homes.hide(album, true).await?) } else { Err(FilesError::NotFound) }
    }

    // Looking at it

    /// The home that something belongs to, and what it is called there.
    pub(crate) async fn where_away(&self, id: Uuid) -> Result<(Uuid, Uuid)> {
        self.away(id).await.map(|away| (away.home, away.theirs))
    }

    pub(crate) async fn file_elsewhere(&self, id: Uuid) -> Result<File> {
        let away = self.away(id).await?;
        self.show_away(away).ok_or(FilesError::NotFound)
    }

    /// Asks the other home for a photo and passes on what it sends.
    pub(crate) async fn fetch(&self, id: Uuid, want: Want, headers: &HeaderMap) -> Result<Response> {
        let Away { home, album, theirs, about, .. } = self.away(id).await?;
        let what = match want {
            Want::Content => "content",
            Want::Motion => "motion",
            Want::Preview(PreviewSize::Small) => "preview/small",
            Want::Preview(PreviewSize::Large) => "preview/large",
            Want::Preview(PreviewSize::Screen) => "preview/screen",
        };
        let mut request = Request::get(format!("/lent/{album}/files/{theirs}/{what}"));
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
            _ => return Err(Homes::read::<()>(answer).await.err().unwrap_or(HomesError::Nonsense).into()),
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

    /// Puts a file of another home among those of this one, where it stays even if they stop sharing it. Of a folder,
    /// everything in it.
    pub(crate) async fn copy_from_elsewhere(&self, viewer: &Viewer, id: Uuid, to: Destination) -> Result<File> {
        self.copy_away(viewer, id, to, DEEPEST).await
    }

    fn copy_away<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: Uuid,
        to: Destination,
        depth: u32,
    ) -> BoxFuture<'a, Result<File>> {
        async move {
            let viewer = &viewer.clone().handing_on();
            let about = self.away(id).await?.about.0;
            if about.kind == FileKind::Folder {
                let new = NewFolder { space: to.space, parent: to.parent, name: about.name, keep_out_of_photos: false };
                let folder = self.create_folder(viewer, new).await?;
                let mut after = 0;
                loop {
                    let page = self.list_elsewhere(id, after).await?;
                    let count = page.len() as i64;
                    for file in page {
                        let into = Destination { space: to.space, parent: Some(folder.id) };
                        let deeper = depth.checked_sub(1).ok_or(HomesError::Nonsense)?;
                        self.copy_away(viewer, file.id, into, deeper).await?;
                    }
                    if count < PAGE {
                        return self.file(viewer, folder.id).await;
                    }
                    after += count;
                }
            }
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
                unsorted: false,
                same_name: SameName::Both,
            };
            let kept = self.take_in(viewer, upload, answer.into_body().into_data_stream()).await?;
            self.file(viewer, kept).await
        }
        .boxed()
    }
}

/// Something that another home shares: what it is called here and there, and what can be done with it.
pub(crate) struct Theirs<'a> {
    pub id: Uuid,
    pub home: Uuid,
    pub area: &'a str,
    pub theirs: Uuid,
    pub name: &'a str,
    pub can_edit: bool,
}

/// Returns what it is called here, which stays the same for as long as it is shared.
async fn keep_share(tx: &mut sqlx::PgConnection, share: Theirs<'_>, version: &str) -> Result<Uuid> {
    Ok(sqlx::query_scalar(
        "insert into albums_elsewhere (id, home, area, theirs, name, version, can_edit) values ($1, $2, $3, $4, $5, $6, $7)
         on conflict (home, area, theirs) do update
             set name = excluded.name, version = excluded.version, can_edit = excluded.can_edit
         returning id",
    )
    .bind(share.id)
    .bind(share.home)
    .bind(share.area)
    .bind(share.theirs)
    .bind(share.name)
    .bind(version)
    .bind(share.can_edit)
    .fetch_one(tx)
    .await?)
}
