use std::ops::Range;

use futures::StreamExt;
use hub_blobs::{BlobId, ByteStream};
use hub_changes::who_deletes_for;
use hub_index::Touch;
use hub_postgres::trash::{self, Unwanted};
use hub_protocol::{
    Audience, Became, ChangeFile, Destination, File, FileKind, FolderPlace, NewFolder, PreviewSize, Seen, free_name,
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde_json::Value;
use sqlx::{PgConnection, types::Json};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    enclosed::{Place, name_outside},
    previews::TRIES,
    unsorted,
};

/// How many files one reply holds at most.
pub(crate) const PAGE: i64 = 500;
/// Characters that say what a file is.
const LONGEST_ABOUT: usize = 300;

pub(crate) struct Motion {
    pub item: Uuid,
    pub mime: String,
    /// Where it is in the content of the item.
    pub within: Range<u64>,
}

#[derive(Clone, sqlx::FromRow)]
pub(crate) struct Item {
    pub id: Uuid,
    pub audience: Uuid,
    pub parent: Option<Uuid>,
    pub kind: String,
    pub name: String,
    pub mime: String,
    pub blob: Option<Vec<u8>>,
    pub len: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub seconds: Option<f32>,
    pub taken_at: SqlTimestamp,
    /// When its content last changed.
    pub edited_at: Option<SqlTimestamp>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub location: Option<String>,
    pub has_preview: bool,
    pub glimpse: Option<Vec<u8>>,
    pub inside: Option<i64>,
    pub out_of_photos: bool,
    /// Where the video is that shows how the photo moves: in the photo itself, or in another item.
    pub motion_at: Option<i64>,
    pub motion_len: Option<i64>,
    pub motion: Option<Uuid>,
    /// Turned or cropped here.
    pub edited: bool,
    /// The best one of those that are nearly equal to it.
    pub stack: Option<Uuid>,
    /// Which document it is in, and where.
    pub within: Option<Json<Place>>,
    pub about: String,
    pub unsorted: bool,
    pub uploaded_by: Uuid,
    pub added_at: SqlTimestamp,
    pub trashed_at: Option<SqlTimestamp>,
    /// See [`File::became`].
    pub became: Option<Uuid>,
    pub was_same: bool,
}

/// `select` for [`Item`], to be continued with a condition on `i`.
macro_rules! items {
    ($rest:literal) => {
        concat!(
            "select i.id, i.audience, i.parent, i.kind, i.name, i.mime, i.blob, b.len, coalesce(i.width, p.width) as width,
                    coalesce(i.height, p.height) as height, i.seconds,
                    i.taken_at, i.edited_at, i.latitude, i.longitude, i.location, i.uploaded_by, i.added_at, i.trashed_at,
                    i.out_of_photos, i.motion_at, i.motion_len, i.motion, i.stack,
                    i.edit is not null as edited, i.about, i.unsorted_at is not null as unsorted, i.became, i.was_same,
                    p.source is not null as has_preview, p.glimpse,
                    case when i.kind = 'folder' then
                        (select count(*) from items c where c.parent = i.id and c.trashed_at is not distinct from i.trashed_at)
                    end as inside,
                    case when i.kind = 'enclosed' then
                        (with recursive up as (
                             select id, parent, kind from items where id = i.parent
                             union all select o.id, o.parent, o.kind from items o join up on o.id = up.parent
                                       where up.kind = 'enclosed')
                         select jsonb_build_object('document', d.id, 'name', d.name, 'mime', d.mime, 'file', f.id,
                                                   'folder', f.parent, 'pages', e.pages, 'under', e.under,
                                                   'about', e.about)
                         from enclosed e, items d, up f where e.item = i.id and d.id = i.parent and f.kind <> 'enclosed')
                    end as within
             from items i left join blobs b on b.id = i.blob
             left join previews p on p.source = i.blob and p.size = 'small' ",
            $rest
        )
    };
}
pub(crate) use items;

pub(crate) fn blob_id(bytes: &[u8]) -> Result<BlobId> {
    let bytes = bytes.try_into().map_err(|_| FilesError::Storage(hub_blobs::Error::BadId))?;
    Ok(BlobId::from_bytes(bytes))
}

/// Whether something is a file or folder of its own, and not a part of one.
pub(crate) fn is_shown(kind: &str) -> bool {
    matches!(kind, "folder" | "photo" | "video" | "file")
}

pub(crate) fn kind_name(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Folder => "folder",
        FileKind::Photo => "photo",
        FileKind::Video => "video",
        FileKind::File => "file",
        FileKind::Part => "part",
        FileKind::Enclosed => "enclosed",
    }
}

impl Item {
    pub fn show(self, viewer: &Viewer) -> File {
        File {
            id: self.id,
            home: None,
            space: viewer.space(self.audience),
            parent: self.parent,
            kind: match self.kind.as_str() {
                "folder" => FileKind::Folder,
                "photo" => FileKind::Photo,
                "video" => FileKind::Video,
                "part" => FileKind::Part,
                "enclosed" => FileKind::Enclosed,
                _ => FileKind::File,
            },
            name: self.name,
            mime: self.mime,
            size: self.len.unwrap_or_default() as u64,
            width: self.width.map(|n| n as u32),
            height: self.height.map(|n| n as u32),
            seconds: self.seconds,
            taken_at: self.taken_at.to_jiff(),
            place: self.latitude.zip(self.longitude),
            location: self.location.unwrap_or_default(),
            has_preview: self.has_preview,
            glimpse: self.glimpse.map(Into::into),
            inside: self.inside.map(|n| n as u64),
            keep_out_of_photos: self.out_of_photos,
            // The video shows it as it was taken.
            moves: !self.edited && (self.motion.is_some() || self.motion_at.is_some()),
            motion: self.motion,
            within: self.within.map(|Json(place)| place.into()),
            about: self.about,
            unsorted: self.unsorted,
            uploaded_by: self.uploaded_by,
            added_at: self.added_at.to_jiff(),
            trashed_at: self.trashed_at.map(SqlTimestamp::to_jiff),
            became: self.became.map(|file| Became { file, was_same: self.was_same }),
        }
    }
}

/// How Activity shows that something was deleted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tells {
    /// As one line with whatever this person deletes at the same moment.
    ByItself,
    /// As a part of what is done right now.
    WithTheRest,
    /// Something else says it.
    Nothing,
}

/// Which folder something gets into when other people see it than before.
enum Lands {
    In(Option<Uuid>),
    /// The one that it was in when these people could see it the last time, if there still is one.
    WhereItWas,
    /// The same for each photo, and this album comes along.
    WithAlbum(Uuid),
}

/// Why somebody can't hide something that others have added, of `count` things that belong together.
fn only_theirs(count: usize) -> &'static str {
    match count {
        1 => "Only the person who added this can hide it from others",
        _ => "Someone else added some of this. Only they can hide it from others",
    }
}

impl Files {
    pub(crate) async fn item(&self, viewer: &Viewer, id: Uuid) -> Result<Item> {
        sqlx::query_as(items!("where i.id = $1 and i.audience = any($2)"))
            .bind(id)
            .bind(viewer.audiences())
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)
    }

    /// The file with this id, or the one that it became.
    pub async fn file(&self, viewer: &Viewer, id: Uuid) -> Result<File> {
        match self.item(viewer, id).await {
            Err(FilesError::NotFound) => self.file_elsewhere(id).await,
            Ok(item) if item.became.is_some() => match self.became(viewer, id).await? {
                Some(other) => Ok(self.item(viewer, other).await?.show(viewer)),
                None => Ok(item.show(viewer)),
            },
            item => Ok(item?.show(viewer)),
        }
    }

    /// The same for several of them at once, also of those in the trash. Those that nobody may see or that are gone are
    /// missing.
    pub async fn some(&self, viewer: &Viewer, ids: &[Uuid]) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!("where i.id = any($1) and i.audience = any($2)"))
            .bind(ids)
            .bind(viewer.audiences())
            .fetch_all(&self.0.pool)
            .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// What is in a folder, folders first. Photos and videos that are in no folder are left out at the top: there can be
    /// a whole life of them, and [`wall`](Self::wall) is their place.
    /// What other homes share is at the top too, after everything of this home.
    pub async fn list(&self, viewer: &Viewer, space: Audience, parent: Option<Uuid>, after: i64) -> Result<Vec<File>> {
        let items = self.items_in(viewer, space, parent, after).await?;
        let is_last = items.len() < PAGE as usize;
        let until = after.max(0) + items.len() as i64;
        let mut files: Vec<File> = items.into_iter().map(|item| item.show(viewer)).collect();
        match parent {
            None if is_last && space == Audience::Home => {
                let ours: i64 = sqlx::query_scalar(
                    "select count(*) from items where audience = $1 and parent is null and trashed_at is null
                     and kind not in ('photo', 'video')",
                )
                .bind(viewer.audience(space)?)
                .fetch_one(&self.0.pool)
                .await?;
                let known = until.saturating_sub(ours).max(0) as usize;
                files.extend(self.shared_with_us().await?.into_iter().skip(known));
            }
            Some(folder) if files.is_empty() => match self.list_elsewhere(folder, after).await {
                Err(FilesError::NotFound) => {}
                elsewhere => return elsewhere,
            },
            _ => {}
        }
        Ok(files)
    }

    pub(crate) async fn items_in(
        &self,
        viewer: &Viewer,
        space: Audience,
        parent: Option<Uuid>,
        after: i64,
    ) -> Result<Vec<Item>> {
        Ok(sqlx::query_as(items!(
            "where i.audience = $1 and i.parent is not distinct from $2 and i.trashed_at is null
               and (i.parent is not null or i.kind not in ('photo', 'video'))
             order by i.kind <> 'folder', lower(i.name), i.id limit $3 offset $4"
        ))
        .bind(viewer.audience(space)?)
        .bind(parent)
        .bind(PAGE)
        .bind(after.max(0))
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Every folder there is, without what is in them.
    pub async fn folders(&self, viewer: &Viewer) -> Result<Vec<FolderPlace>> {
        let rows: Vec<(Uuid, Uuid, Option<Uuid>, String)> = sqlx::query_as(
            "select id, audience, parent, name from items
             where audience = any($1) and kind = 'folder' and trashed_at is null",
        )
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        let place =
            |(id, audience, parent, name)| FolderPlace { id, space: viewer.space(audience), parent, name, home: None };
        let mut all: Vec<FolderPlace> = rows.into_iter().map(place).collect();
        all.extend(self.folders_elsewhere().await?);
        Ok(all)
    }

    /// The files that came last. Photos have a wall of their own.
    pub async fn recent(&self, viewer: &Viewer) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($1) and i.trashed_at is null and i.kind not in ('folder', 'part', 'enclosed')
               and (i.parent is not null or i.kind = 'file')
             order by i.added_at desc, i.id desc limit $2"
        ))
        .bind(viewer.audiences())
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// The files and folders with exactly this name, the newest first.
    pub async fn called(&self, viewer: &Viewer, name: &str) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($1) and i.name = $2 and i.trashed_at is null and i.kind not in ('part', 'enclosed')
             order by i.added_at desc, i.id desc limit $3"
        ))
        .bind(viewer.audiences())
        .bind(name)
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// Photos and videos, newest first. `before` is the last one of the previous page.
    pub async fn photos(
        &self,
        viewer: &Viewer,
        space: Option<Audience>,
        before: Option<(Timestamp, Uuid)>,
    ) -> Result<Vec<File>> {
        let audiences = match space {
            Some(space) => vec![viewer.audience(space)?],
            None => viewer.audiences().to_vec(),
        };
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($1) and i.kind in ('photo', 'video') and i.trashed_at is null
               and (i.parent = any(array(select id from out_of_photos))) is not true
               and ($2::timestamptz is null or (i.taken_at, i.id) < ($2, $3))
             order by i.taken_at desc, i.id desc limit $4"
        ))
        .bind(audiences)
        .bind(before.map(|(time, _)| time.to_sqlx()))
        .bind(before.map(|(_, id)| id))
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// What was moved to the trash. Things inside a trashed folder are not listed on their own.
    pub async fn trash(&self, viewer: &Viewer) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($1) and i.trashed_at is not null
               and not exists (select from items p where p.id = i.parent and p.trashed_at = i.trashed_at)
               and not exists (select from items p where p.motion = i.id and p.trashed_at = i.trashed_at)
             order by i.trashed_at desc, i.id limit $2"
        ))
        .bind(viewer.audiences())
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    pub async fn create_folder(&self, viewer: &Viewer, folder: NewFolder) -> Result<File> {
        let name = clean_file_name(&folder.name)?;
        let audience = viewer.audience(folder.space)?;
        match (self.check_folder(audience, folder.parent).await, folder.parent) {
            (Err(FilesError::NotFound), Some(parent)) => return self.create_folder_elsewhere(parent, folder).await,
            (there, _) => there?,
        }
        let id = add_folder(&mut *self.0.pool.acquire().await?, viewer, audience, &name, &folder).await?;
        self.has_new_folder(viewer, id, audience).await
    }

    /// The folder of that name, which is made if there is none. Upper and lower case don't matter.
    pub async fn folder_called(&self, viewer: &Viewer, folder: NewFolder) -> Result<File> {
        let name = clean_file_name(&folder.name)?;
        let audience = viewer.audience(folder.space)?;
        match (self.check_folder(audience, folder.parent).await, folder.parent) {
            (Err(FilesError::NotFound), Some(parent)) => return self.folder_called_elsewhere(parent, folder).await,
            (there, _) => there?,
        }
        let mut tx = self.0.pool.begin().await?;
        // Several files that go into it can come at the same time.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended(concat_ws('/', 'folder', $1, $2, $3), 0))")
            .bind(audience)
            .bind(folder.parent)
            .bind(name.to_lowercase())
            .execute(&mut *tx)
            .await?;
        let there: Option<Uuid> = sqlx::query_scalar(
            "select id from items where audience = $1 and parent is not distinct from $2 and lower(name) = $3
               and kind = 'folder' and trashed_at is null
             order by added_at, id limit 1",
        )
        .bind(audience)
        .bind(folder.parent)
        .bind(name.to_lowercase())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(there) = there {
            tx.rollback().await?;
            return self.file(viewer, there).await;
        }
        let id = add_folder(&mut tx, viewer, audience, &name, &folder).await?;
        tx.commit().await?;
        self.has_new_folder(viewer, id, audience).await
    }

    async fn has_new_folder(&self, viewer: &Viewer, id: Uuid, audience: Uuid) -> Result<File> {
        viewer.touched(id, audience, Touch::Added);
        self.home_changed();
        self.file(viewer, id).await
    }

    /// Makes sure that things can be put into a folder.
    pub(crate) async fn check_folder(&self, audience: Uuid, folder: Option<Uuid>) -> Result<()> {
        let Some(folder) = folder else { return Ok(()) };
        let found: bool = sqlx::query_scalar(
            "select exists (select from items
             where id = $1 and audience = $2 and kind = 'folder' and trashed_at is null)",
        )
        .bind(folder)
        .bind(audience)
        .fetch_one(&self.0.pool)
        .await?;
        if found { Ok(()) } else { Err(FilesError::NotFound) }
    }

    pub async fn change(&self, viewer: &Viewer, id: Uuid, change: ChangeFile) -> Result<File> {
        let item = match self.own_item(viewer, id).await {
            Err(FilesError::NotFound) => return self.change_elsewhere(id, change).await,
            item => item?,
        };
        if let Some(name) = change.name {
            sqlx::query("update items set name = $2 where id = $1")
                .bind(id)
                .bind(clean_file_name(&name)?)
                .execute(&self.0.pool)
                .await?;
        }
        if let Some(about) = change.about {
            sqlx::query("update items set about = $2 where id = $1")
                .bind(id)
                .bind(hub_words::shortened(&about.replace('\0', ""), LONGEST_ABOUT))
                .execute(&self.0.pool)
                .await?;
        }
        match change.unsorted {
            Some(true) => {
                unsorted::mark(&mut *self.0.pool.acquire().await?, id, viewer.user).await?;
                self.0.new_unsorted.notify_one();
            }
            Some(false) => self.are_sorted(&[id]).await?,
            None if change.move_to.is_some() => self.are_sorted(&[id]).await?,
            None => {}
        }
        if let Some(keep_out) = change.keep_out_of_photos {
            if item.kind != "folder" {
                return Err(FilesError::BadRequest("Only folders can be hidden from Photos".into()));
            }
            sqlx::query("update items set out_of_photos = $2 where id = $1")
                .bind(id)
                .bind(keep_out)
                .execute(&self.0.pool)
                .await?;
            self.0.new_faces.notify_one();
        }
        if let Some(destination) = change.move_to {
            // Before anything moves, because the two only belong together as long as they are in one place.
            let video = if change.whole { self.video_of(viewer, &item).await? } else { None };
            self.move_item(viewer, &item, destination).await?;
            if let Some(video) = video {
                self.move_item(viewer, &video, destination).await?;
            }
        }
        viewer.touched(id, item.audience, Touch::Changed);
        self.home_changed();
        self.file(viewer, id).await
    }

    /// The video of a photo that moves, unless it is inside the photo or already goes everywhere with it.
    async fn video_of(&self, viewer: &Viewer, photo: &Item) -> Result<Option<Item>> {
        let Some(video) = photo.motion else { return Ok(None) };
        Ok(Some(self.item(viewer, video).await?).filter(|video| video.kind != "part"))
    }

    async fn move_item(&self, viewer: &Viewer, item: &Item, to: Destination) -> Result<()> {
        let audience = viewer.audience(to.space)?;
        self.check_folder(audience, to.parent).await?;
        let inside: Vec<Item> = self.with_contents(&[item.id]).await?;
        if inside.iter().any(|i| Some(i.id) == to.parent) {
            return Err(FilesError::BadRequest("A folder can't be moved into itself".into()));
        }
        if audience == item.audience {
            sqlx::query("update items set parent = $2 where id = $1")
                .bind(item.id)
                .bind(to.parent)
                .execute(&self.0.pool)
                .await?;
            return Ok(());
        }
        self.show_all_to(viewer, &[item.id], &inside, to.space, Lands::In(to.parent)).await
    }

    /// Lets these people see a file, or a folder with everything in it, and nobody else. It goes back to the folder and the
    /// albums that it was in when they could see it the last time.
    pub(crate) async fn show_item_to(&self, viewer: &Viewer, id: Uuid, space: Audience) -> Result<()> {
        let item = self.own_item(viewer, id).await?;
        if item.audience == viewer.audience(space)? {
            return Ok(());
        }
        let video = self.video_of(viewer, &item).await?.map(|video| video.id);
        let all: Vec<Uuid> = [id].into_iter().chain(video).collect();
        let inside = self.with_contents(&all).await?;
        self.show_all_to(viewer, &all, &inside, space, Lands::WhereItWas).await?;
        viewer.touched(id, item.audience, Touch::Changed);
        Ok(())
    }

    /// The same for an album with all photos in it. They leave the other albums that they are in, because each album belongs
    /// to the people who see it.
    pub(crate) async fn show_album_to(&self, viewer: &Viewer, album: Uuid, space: Audience) -> Result<()> {
        let audience = self.album_audience(viewer, album).await?;
        if audience == viewer.audience(space)? {
            return Ok(());
        }
        let photos: Vec<Item> = sqlx::query_as(items!(
            "join album_items ai on ai.item = i.id where ai.album = $1 and i.trashed_at is null"
        ))
        .bind(album)
        .fetch_all(&self.0.pool)
        .await?;
        let mut all: Vec<Uuid> = Vec::new();
        for photo in &photos {
            all.push(photo.id);
            all.extend(self.video_of(viewer, photo).await?.map(|video| video.id));
        }
        let inside = self.with_contents(&all).await?;
        self.show_all_to(viewer, &all, &inside, space, Lands::WithAlbum(album)).await?;
        viewer.touched(album, audience, Touch::Changed);
        Ok(())
    }

    /// Why this person can't hide these from anyone who sees them now, with everything that is in them.
    pub(crate) async fn why_they_stay(&self, viewer: &Viewer, ids: &[Uuid]) -> Result<Option<&'static str>> {
        let (all, theirs): (i64, i64) = sqlx::query_as(
            "with recursive tree as (
                 select unnest($1::uuid[]) as id union select c.id from items c join tree on c.parent = tree.id
             ) select count(*), count(*) filter (where i.uploaded_by <> $2) from items i join tree using (id)",
        )
        .bind(ids)
        .bind(viewer.user)
        .fetch_one(&self.0.pool)
        .await?;
        Ok((theirs > 0).then(|| only_theirs(all as usize)))
    }

    /// `all` is what moves, and `inside` that together with everything in it. All of it belongs to one audience.
    async fn show_all_to(
        &self,
        viewer: &Viewer,
        all: &[Uuid],
        inside: &[Item],
        space: Audience,
        lands: Lands,
    ) -> Result<()> {
        let audience = viewer.audience(space)?;
        if inside.iter().any(|i| viewer.takes_away(i.audience, space) && i.uploaded_by != viewer.user) {
            return Err(FilesError::NotAllowed(only_theirs(inside.len())));
        }
        // What a file held before was not meant for the others. It stays with those who could see it.
        let versions = self.versions_in(all).await?;
        let inside: Vec<&Item> = inside.iter().filter(|i| !versions.contains(&i.id)).collect();
        // The other audience has another key, so everything is sealed again first.
        for i in &inside {
            if let Some(blob) = &i.blob {
                self.copy_to_audience(blob, i.audience, audience).await?;
            }
        }
        let ids: Vec<Uuid> = inside.iter().map(|i| i.id).collect();
        let (chosen, folder, album) = match lands {
            Lands::In(folder) => (true, folder, None),
            Lands::WhereItWas => (false, None, None),
            Lands::WithAlbum(album) => (false, None, Some(album)),
        };
        let mut tx = self.0.pool.begin().await?;
        sqlx::query(
            "update items v set kind = i.kind, parent = null, trashed_at = now(), replaced_at = null, stays = false
             from items i where i.id = v.parent and v.id = any($1)",
        )
        .bind(&versions)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "update items set audience = $2,
                parent = case when id <> all($3) then parent when $4 then $5 else
                    (select folder.id from items folder where folder.id = items.came_from
                        and folder.audience = $2 and folder.kind = 'folder' and folder.trashed_at is null) end,
                came_from = case when id = any($3) then parent else came_from end,
                blob = (select there.id from blobs here join blobs there on there.content = here.content
                        where here.id = items.blob and there.audience = $2)
             where id = any($1)",
        )
        .bind(&ids)
        .bind(audience)
        .bind(all)
        .bind(chosen)
        .bind(folder)
        .execute(&mut *tx)
        .await?;
        sqlx::query("update blobs set keep_until = now() where id in (select blob from items where id = any($1))")
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
        // Albums belong to an audience too, and posts to everybody.
        sqlx::query(
            "with gone as (
                delete from album_items where item = any($1) and album is distinct from $2 returning item, album, added_at)
             insert into left_albums (item, album, added_at) select * from gone on conflict do nothing",
        )
        .bind(&ids)
        .bind(album)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "with back as (
                delete from left_albums l using albums a
                where l.item = any($1) and a.id = l.album and a.audience = $2 returning l.item, l.album, l.added_at)
             insert into album_items (item, album, added_at) select * from back on conflict do nothing",
        )
        .bind(&ids)
        .bind(audience)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from set_items where item = any($1)").bind(&ids).execute(&mut *tx).await?;
        if let Some(album) = album {
            sqlx::query("update albums set audience = $2 where id = $1")
                .bind(album)
                .bind(audience)
                .execute(&mut *tx)
                .await?;
            // What is in the trash stays with those who saw it.
            sqlx::query("delete from album_items where album = $1 and item <> all($2)")
                .bind(album)
                .bind(&ids)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.0.new_pictures.notify_one();
        self.home_changed();
        self.remove_unused_blobs().await
    }

    /// A copy of a file, or of a folder with everything in it.
    pub(crate) async fn copy(&self, viewer: &Viewer, id: Uuid, to: Destination, name: &str) -> Result<Uuid> {
        let name = clean_file_name(name)?;
        let item = self.item(viewer, id).await?;
        let audience = viewer.audience(to.space)?;
        self.check_folder(audience, to.parent).await?;
        let versions = self.versions_in(&[id]).await?;
        let is_copied = |i: &Item| i.id == id || i.trashed_at.is_none() && !versions.contains(&i.id);
        let inside: Vec<Item> = self.with_contents(&[id]).await?.into_iter().filter(is_copied).collect();
        for blob in inside.iter().filter_map(|i| i.blob.as_deref()) {
            self.copy_to_audience(blob, item.audience, audience).await?;
        }
        let old: Vec<Uuid> = inside.iter().map(|i| i.id).collect();
        let new: Vec<Uuid> = inside.iter().map(|_| Uuid::now_v7()).collect();
        // Outside of its document, a picture is a photo like any other. So is what a file held before.
        let kind = match item.kind.as_str() {
            "enclosed" | "part" => kind_name(hub_media::kind(&item.mime, &item.name).0),
            kind => kind,
        };
        let mut tx = self.0.pool.begin().await?;
        sqlx::query(
            "with copies as (select * from unnest($1::uuid[], $2::uuid[]) as c (old, new))
             insert into items (id, audience, parent, kind, name, mime, blob, width, height, seconds, taken_at,
                                latitude, longitude, uploaded_by, out_of_photos, live_name, motion_at, motion_len,
                                edit, edited_from, about)
             select c.new, $3, case when i.id = $4 then $5 else p.new end, case when i.id = $4 then $8 else i.kind end,
                    case when i.id = $4 then $6 else i.name end, i.mime,
                    (select there.id from blobs here join blobs there on there.content = here.content
                     where here.id = i.blob and there.audience = $3),
                    i.width, i.height, i.seconds, i.taken_at, i.latitude, i.longitude, $7, i.out_of_photos,
                    i.live_name, i.motion_at, i.motion_len, i.edit, i.edited_from, i.about
             from copies c join items i on i.id = c.old left join copies p on p.old = i.parent",
        )
        .bind(&old)
        .bind(&new)
        .bind(audience)
        .bind(id)
        .bind(to.parent)
        .bind(name)
        .bind(viewer.user)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "with copies as (select * from unnest($1::uuid[], $2::uuid[]) as c (old, new)),
                  apart as (insert into taken_apart (item, version)
                            select c.new, t.version from copies c join taken_apart t on t.item = c.old)
             insert into enclosed (item, nr, pages, under, about, words)
             select c.new, e.nr, e.pages, e.under, e.about, e.words
             from copies c join enclosed e on e.item = c.old join items i on i.id = c.new and i.kind = 'enclosed'",
        )
        .bind(&old)
        .bind(&new)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.0.new_pictures.notify_one();
        self.home_changed();
        old.iter().position(|old| *old == id).map(|at| new[at]).ok_or(FilesError::NotFound)
    }

    /// The same under its own name, or with a number after it if that is taken.
    pub async fn copy_beside(&self, viewer: &Viewer, id: Uuid, to: Destination) -> Result<File> {
        let item = match self.item(viewer, id).await {
            Err(FilesError::NotFound) => return self.copy_from_elsewhere(viewer, id, to).await,
            item => item?,
        };
        if item.trashed_at.is_some() {
            return Err(FilesError::NotFound);
        }
        if let Some(folder) = to.parent
            && let Err(FilesError::NotFound) = self.check_folder(viewer.audience(to.space)?, to.parent).await
        {
            return self.copy_to_elsewhere(viewer, item, folder).await;
        }
        let taken = self.names_in(viewer.audience(to.space)?, to.parent).await?;
        let name = free_name(&name_outside(&item), item.kind == "folder", |name| taken.contains(&name.to_lowercase()));
        let copy = self.copy(viewer, id, to, &name).await?;
        viewer.touched(copy, viewer.audience(to.space)?, Touch::Added);
        self.file(viewer, copy).await
    }

    /// The names in a folder, in lower case.
    pub(crate) async fn names_in(&self, audience: Uuid, folder: Option<Uuid>) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "select lower(name) from items where audience = $1 and parent is not distinct from $2 and trashed_at is null",
        )
        .bind(audience)
        .bind(folder)
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Says that somebody made these who does not live here, see [`Viewer::handing_on`].
    pub async fn come_from_outside(&self, viewer: &Viewer, ids: &[Uuid]) -> Result<()> {
        for id in ids {
            self.item(viewer, *id).await?;
        }
        sqlx::query("select comes_from_outside($1)").bind(ids).execute(&self.0.pool).await?;
        Ok(())
    }

    async fn copy_to_audience(&self, blob: &[u8], from: Uuid, to: Uuid) -> Result<()> {
        let kept = sqlx::query(
            "update blobs there set keep_until = now() + interval '1 day' from blobs here
             where here.id = $1 and there.content = here.content and there.audience = $2",
        )
        .bind(blob)
        .bind(to)
        .execute(&self.0.pool)
        .await?;
        if kept.rows_affected() > 0 {
            return Ok(());
        }
        let content = self.0.store.read(&blob_id(blob)?, &self.key(from).await?, 0..u64::MAX).await?;
        let stored = self.0.store.put(&self.key(to).await?, content).await?;
        let mut tx = self.0.pool.begin().await?;
        let added = add_blob(&mut tx, to, &stored).await?;
        sqlx::query(
            "update blobs set keep_until = now() + interval '1 day', outside = from_there.outside
             from (select outside from blobs where id = $2) from_there where id = $1",
        )
        .bind(added.as_bytes())
        .bind(blob)
        .execute(&mut *tx)
        .await?;
        // Whoever shares a photo right after it came may be faster than its previews.
        sqlx::query(
            "insert into preview_jobs (blob) select $1
             where exists (select from previews where source = $2)
                 or exists (select from preview_jobs where blob = $2 and tries < $3)
             on conflict do nothing",
        )
        .bind(added.as_bytes())
        .bind(blob)
        .bind(TRIES)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The item and everything below it.
    async fn with_contents(&self, ids: &[Uuid]) -> Result<Vec<Item>> {
        Ok(sqlx::query_as(items!(
            "where i.id in (with recursive tree as (
                 select unnest($1::uuid[]) as id union select c.id from items c join tree on c.parent = tree.id
             ) select id from tree)"
        ))
        .bind(ids)
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// `seen` is what the person thinks they delete. If there is anything else, nothing happens.
    ///
    /// With `whole`, a photo that moves takes its video along. Everyone who saw it finds that in Activity.
    pub async fn move_to_trash(&self, viewer: &Viewer, id: Uuid, seen: Option<Seen>, whole: bool) -> Result<()> {
        self.put_in_trash(viewer, id, seen, whole, Tells::ByItself).await
    }

    /// The same, with its video, for what is a part of something that Activity shows already.
    pub async fn move_to_trash_as_part(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        self.put_in_trash(viewer, id, None, true, Tells::Nothing).await
    }

    /// The same for what goes together with something that is not a file, so that undoing that restores this too.
    pub async fn move_to_trash_with_it(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        self.put_in_trash(viewer, id, None, true, Tells::WithTheRest).await
    }

    async fn put_in_trash(
        &self,
        viewer: &Viewer,
        id: Uuid,
        seen: Option<Seen>,
        whole: bool,
        tells: Tells,
    ) -> Result<()> {
        let item = match self.own_item(viewer, id).await {
            Err(FilesError::NotFound) => return self.remove_elsewhere(id).await,
            item => item?,
        };
        let video = if whole { self.video_of(viewer, &item).await? } else { None };
        let all: Vec<Uuid> = [id].into_iter().chain(video.map(|video| video.id)).collect();
        // Everything gets the same time, so that bringing it back does not bring back what was trashed earlier.
        let mut tx = self.0.pool.begin().await?;
        let trashed: Vec<(String, i64)> = sqlx::query_as(
            "with recursive tree as (
                 select unnest($1::uuid[]) as id union select c.id from items c join tree on c.parent = tree.id
             ) update items set trashed_at = now() where id in (select id from tree) and trashed_at is null
               returning kind, old.changed::text::bigint",
        )
        .bind(all)
        .fetch_all(&mut *tx)
        .await?;
        // The same as the tree shows.
        let revisions: Vec<i64> = trashed.into_iter().filter(|(kind, _)| is_shown(kind)).map(|(_, at)| at).collect();
        let latest = revisions.iter().copied().max().unwrap_or_default();
        if seen.is_some_and(|seen| (seen.things, seen.latest) != (revisions.len() as u64, latest as u64)) {
            return Err(FilesError::Conflict);
        }
        // Nobody here did what somebody in another home does.
        if tells != Tells::Nothing && !viewer.person.is_nil() && !revisions.is_empty() {
            let mut by = who_deletes_for(viewer.person, viewer.space(item.audience));
            if tells == Tells::ByItself {
                by = by.at_once(&mut tx).await?;
            }
            let line = Unwanted { table: None, id, kind: &item.kind, name: &item.name, about: &Value::Null };
            trash::throw_away(&mut tx, by, line).await?;
        }
        tx.commit().await?;
        viewer.deleted(id, item.audience, (&item.kind, &item.name));
        self.show_deleted(viewer, item.audience);
        Ok(())
    }

    /// The video that went into the trash together with a photo.
    async fn video_in_trash(&self, viewer: &Viewer, photo: &Item) -> Result<Option<Uuid>> {
        let video = self.video_of(viewer, photo).await?;
        let together =
            |video: &Item| video.trashed_at.map(SqlTimestamp::to_jiff) == photo.trashed_at.map(SqlTimestamp::to_jiff);
        Ok(video.filter(together).map(|video| video.id))
    }

    pub async fn bring_back(&self, viewer: &Viewer, id: Uuid) -> Result<File> {
        let item = self.own_item(viewer, id).await?;
        let Some(trashed_at) = item.trashed_at else { return Ok(item.show(viewer)) };
        let parent = match self.check_folder(item.audience, item.parent).await {
            Ok(()) => item.parent,
            // Its folder is gone, so it goes to the top.
            Err(FilesError::NotFound) => None,
            Err(error) => return Err(error),
        };
        let all: Vec<Uuid> = [id].into_iter().chain(self.video_in_trash(viewer, &item).await?).collect();
        let mut tx = self.0.pool.begin().await?;
        let restored: Vec<Uuid> = sqlx::query_scalar(
            "with recursive tree as (
                 select unnest($1::uuid[]) as id union select c.id from items c join tree on c.parent = tree.id
             ) update items set trashed_at = null, became = null, was_same = false,
                 parent = case when id = any($1) then $3 else parent end
               where id in (select id from tree) and trashed_at = $2 returning id",
        )
        .bind(all)
        .bind(trashed_at)
        .bind(parent)
        .fetch_all(&mut *tx)
        .await?;
        // Activity says that it was restored.
        trash::restore(&mut tx, id, viewer.person).await?;
        tx.commit().await?;
        // Folders in it can be shared too.
        self.0.homes.share_again(&restored, trashed_at.to_jiff()).await?;
        viewer.touched(id, item.audience, Touch::Added);
        self.show_deleted(viewer, item.audience);
        self.file(viewer, id).await
    }

    /// Deletes something in the trash for good, whatever restore points there are, because a person asked for it.
    pub async fn erase(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        let item = self.own_item(viewer, id).await?;
        if item.trashed_at.is_none() {
            return Err(FilesError::BadRequest("Move it to the trash first".into()));
        }
        let inside = self.with_contents(&[id]).await?;
        if !viewer.is_owner && inside.iter().any(|i| i.uploaded_by != viewer.user) {
            return Err(FilesError::NotAllowed("Only the person who added this can delete it permanently"));
        }
        let all: Vec<Uuid> = [id].into_iter().chain(self.video_in_trash(viewer, &item).await?).collect();
        sqlx::query("delete from items where id = any($1)").bind(all).execute(&self.0.pool).await?;
        trash::lose(&self.0.pool, &inside.iter().map(|item| item.id).collect::<Vec<_>>()).await?;
        viewer.deleted(id, item.audience, (&item.kind, &item.name));
        self.show_deleted(viewer, item.audience);
        self.home_changed();
        self.remove_unused_blobs().await
    }

    /// Part of the content. `of` is the fingerprint of the content that the person knows of, so that nobody puts a file
    /// together from two versions.
    pub async fn content(&self, viewer: &Viewer, id: Uuid, range: Range<u64>, of: Option<&[u8]>) -> Result<ByteStream> {
        let item = self.item(viewer, id).await?;
        let blob = blob_id(item.blob.as_deref().ok_or(FilesError::NotFound)?)?;
        if let Some(of) = of {
            let same: bool = sqlx::query_scalar("select exists (select from blobs where id = $1 and content = $2)")
                .bind(blob.as_bytes())
                .bind(of)
                .fetch_one(&self.0.pool)
                .await?;
            if !same {
                return Err(FilesError::Conflict);
            }
        }
        Ok(self.0.store.read(&blob, &self.key(item.audience).await?, range).await?)
    }

    /// The video that shows how a photo moves: what kind it is, how long, and part of it.
    pub(crate) async fn motion(&self, viewer: &Viewer, id: Uuid) -> Result<Motion> {
        let item = self.item(viewer, id).await?;
        if let Some(video) = item.motion {
            let video = self.item(viewer, video).await?;
            let len = video.len.unwrap_or_default() as u64;
            return Ok(Motion { item: video.id, mime: video.mime, within: 0..len });
        }
        let (at, len) = item.motion_at.zip(item.motion_len).ok_or(FilesError::NotFound)?;
        Ok(Motion { item: id, mime: "video/mp4".into(), within: at as u64..(at + len) as u64 })
    }

    pub async fn preview(&self, viewer: &Viewer, id: Uuid, size: PreviewSize) -> Result<ByteStream> {
        let item = self.item(viewer, id).await?;
        if size == PreviewSize::Screen
            && let Some(jpeg) = self.sharp_preview(&item).await?
        {
            return Ok(futures::stream::iter([Ok(jpeg.into())]).boxed());
        }
        match self.stored_preview(&item, size).await {
            Err(FilesError::Storage(hub_blobs::Error::NotFound(_))) => {
                self.remake_previews(&item).await?;
                self.stored_preview(&item, size).await
            }
            read => read,
        }
    }

    async fn stored_preview(&self, item: &Item, size: PreviewSize) -> Result<ByteStream> {
        let blob: Vec<u8> = sqlx::query_scalar("select blob from previews where source = $1 and size = $2")
            .bind(&item.blob)
            .bind(preview_name(size))
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)?;
        Ok(self.0.store.read(&blob_id(&blob)?, &self.key(item.audience).await?, 0..u64::MAX).await?)
    }
}

async fn add_folder(
    tx: &mut PgConnection,
    viewer: &Viewer,
    audience: Uuid,
    name: &str,
    folder: &NewFolder,
) -> Result<Uuid> {
    Ok(sqlx::query_scalar(
        "insert into items (audience, parent, kind, name, uploaded_by, out_of_photos)
         values ($1, $2, 'folder', $3, $4, $5) returning id",
    )
    .bind(audience)
    .bind(folder.parent)
    .bind(name)
    .bind(viewer.user)
    .bind(folder.keep_out_of_photos)
    .fetch_one(tx)
    .await?)
}

/// Notes a stored file and returns the one to use, which is an older one if two were stored at the same moment.
pub(crate) async fn add_blob(tx: &mut PgConnection, audience: Uuid, stored: &hub_blobs::Stored) -> Result<BlobId> {
    // Updating nothing still locks the row, so it cannot be tidied away before something refers to it.
    let id: Vec<u8> = sqlx::query_scalar(
        "insert into blobs (id, audience, content, len) values ($1, $2, $3, $4)
         on conflict (audience, content) do update set len = excluded.len returning id",
    )
    .bind(stored.id.as_bytes())
    .bind(audience)
    .bind(stored.content.as_bytes())
    .bind(stored.len as i64)
    .fetch_one(tx)
    .await?;
    blob_id(&id)
}

pub(crate) fn preview_name(size: PreviewSize) -> &'static str {
    match size {
        PreviewSize::Small => "small",
        // Made from the photo itself, unless there is no more in it than this.
        PreviewSize::Large | PreviewSize::Screen => "large",
    }
}

/// A name every system can store, because apps save files under it.
pub(crate) fn clean_file_name(name: &str) -> Result<String> {
    let name: String = name.chars().map(|c| if r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let name = name.nfc().filter(|c| !c.is_control()).collect::<String>();
    let name = name.trim();
    // As long as file systems allow.
    if name.is_empty() || name.len() > 255 {
        return Err(FilesError::BadRequest("The name is empty or too long".into()));
    }
    if name.chars().all(|c| c == '.') {
        return Err(FilesError::BadRequest("The name needs at least one letter or number".into()));
    }
    Ok(name.into())
}
