//! What other homes may see of the albums, folders and files here, and what they may do with them. Somebody with a link
//! gets to the same, and only looks.
//!
//! Nothing leaves this home until somebody over there looks at it, and they never learn where a photo was taken. Who may
//! see what is in the list of `hub-homes`, which is asked every time.

use std::ops::Range;

use bytes::Bytes;
use futures::{Stream, TryStreamExt, future::BoxFuture};
use hub_blobs::ByteStream;
use hub_homes::{Content, FromHome, Gave, HomesError, Outsider, Result as HomesResult, Shareable, Sharer};
use hub_media::{Blot, Ink};
use hub_protocol::{
    Audience, ChangeFile, Destination, FileKind, List, NewFolder, NewUpload, Replaces, SameName,
    homes::{ALBUMS, Access, FILES},
};
use hub_talk::Subject;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    elsewhere::{Lent, LentPhoto},
    items::{Item, PAGE, is_shown, items},
};

pub(crate) const MAY_SAY_WHERE: &str =
    "Other homes only get a small version, because this format may include the location";

const ONLY_LOOK: FilesError = FilesError::NotAllowed("You can only view this");

/// Albums, as things that people can share.
pub struct SharedAlbums(pub Files);

impl Shareable for SharedAlbums {
    fn area(&self) -> &'static str {
        ALBUMS
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<hub_homes::Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse::<Uuid>() else { return Ok(None) };
            let viewer = self.0.viewer(sharer.account, sharer.person, false).await?;
            let audience = match self.0.album_audience(&viewer, id).await {
                Err(FilesError::NotFound) => return Ok(None),
                audience => audience?,
            };
            let album = self.0.lent_albums(&[id]).await?.pop();
            Ok(album.map(|album| hub_homes::Thing {
                name: album.name,
                icon: None,
                ways: vec![Access::Read, Access::Edit],
                audience: viewer.space(audience),
                can_move: true,
                state: album.version,
                shows: vec![],
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse::<Uuid>() else { return Ok(None) };
            let viewer = self.0.viewer(sharer.account, sharer.person, false).await?;
            let photos: Vec<Uuid> = sqlx::query_scalar(
                "select i.id from items i join album_items ai on ai.item = i.id
                 where ai.album = $1 and i.trashed_at is null",
            )
            .bind(id)
            .fetch_all(&self.0.0.pool)
            .await?;
            Ok(self.0.why_they_stay(&viewer, &photos).await?.map(str::to_owned))
        })
    }

    fn show_to<'a>(&'a self, sharer: Sharer, item: &'a str, audience: Audience) -> BoxFuture<'a, HomesResult<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            let viewer = self.0.viewer(sharer.account, sharer.person, false).await.map_err(HomesError::from)?;
            self.0.show_album_to(&viewer, id, audience).await.map_err(HomesError::from)
        })
    }

    /// Albums, and what else shows a set of photos, such as a post.
    fn around(&self, _: Sharer, id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<(String, Uuid)>>> {
        let sets = sqlx::query_as(
            "select $2, album from album_items where item = $1
             union all select s.area, s.id from set_items i join sets s on s.id = i.set_id where i.item = $1",
        );
        Box::pin(async move { Ok(sets.bind(id).bind(ALBUMS).fetch_all(&self.0.0.pool).await?) })
    }

    fn opens_in_browsers(&self) -> bool {
        true
    }

    fn concerns(&self, topic: &str) -> bool {
        matches!(topic, "albums" | "files")
    }
}

impl From<FilesError> for HomesError {
    fn from(error: FilesError) -> Self {
        match error {
            FilesError::NotFound => Self::NotFound,
            FilesError::NotAllowed(why) => Self::Refused(why.into()),
            FilesError::BadRequest(why) => Self::Refused(why),
            FilesError::Homes(error) => error,
            other => Self::Thing(other.into()),
        }
    }
}

/// Folders and single files, as things that people can share.
pub struct SharedFiles(pub Files);

impl Shareable for SharedFiles {
    fn area(&self) -> &'static str {
        FILES
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<hub_homes::Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse::<Uuid>() else { return Ok(None) };
            let viewer = self.0.viewer(sharer.account, sharer.person, false).await?;
            let item = match self.0.item(&viewer, id).await {
                Ok(item) if item.trashed_at.is_none() && is_shown(&item.kind) => item,
                Ok(_) | Err(FilesError::NotFound) => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            let state: (i64, Option<i64>, i64) = sqlx::query_as(
                "with recursive tree as (
                     select id, blob, changed from items where id = $1
                     union all select c.id, c.blob, c.changed from items c join tree on c.parent = tree.id
                         where c.trashed_at is null and c.kind <> 'enclosed'
                 ) select count(*), max(tree.changed::text::bigint), count(p.source)
                   from tree left join previews p on p.source = tree.blob and p.size = 'small'",
            )
            .bind(id)
            .fetch_one(&self.0.0.pool)
            .await?;
            Ok(Some(hub_homes::Thing {
                icon: Some(item.kind),
                name: item.name,
                ways: vec![Access::Read, Access::Edit],
                audience: viewer.space(item.audience),
                can_move: true,
                state: format!("{state:?}"),
                shows: vec![],
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse::<Uuid>() else { return Ok(None) };
            let viewer = self.0.viewer(sharer.account, sharer.person, false).await?;
            Ok(self.0.why_they_stay(&viewer, &[id]).await?.map(str::to_owned))
        })
    }

    fn show_to<'a>(&'a self, sharer: Sharer, item: &'a str, audience: Audience) -> BoxFuture<'a, HomesResult<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            let viewer = self.0.viewer(sharer.account, sharer.person, false).await.map_err(HomesError::from)?;
            self.0.show_item_to(&viewer, id, audience).await.map_err(HomesError::from)
        })
    }

    /// The folders it is in, the closest first.
    fn around(&self, _: Sharer, id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<(String, Uuid)>>> {
        let folders = sqlx::query_as(
            "with recursive up as (
                 select id, parent, 0 as height from items where id = $1
                 union all select o.id, o.parent, up.height + 1 from items o join up on o.id = up.parent
             ) select $2, id from up where height > 0 order by height",
        );
        Box::pin(async move { Ok(folders.bind(id).bind(FILES).fetch_all(&self.0.0.pool).await?) })
    }

    fn opens_in_browsers(&self) -> bool {
        true
    }

    fn concerns(&self, topic: &str) -> bool {
        topic == "files"
    }
}

/// What people read about a file that left the home.
pub(crate) fn content_of(kind: &str) -> Content {
    match kind {
        "photo" => Content::Photo,
        "video" => Content::Video,
        _ => Content::Other,
    }
}

/// Somebody from another home or with a link, and what they came for.
pub(crate) struct Guest {
    /// Only sees what belongs to the audience of that one thing.
    pub viewer: Viewer,
    can_edit: bool,
    /// The album, set, folder or file.
    thing: Uuid,
    /// The part of the hub that shares it.
    area: String,
}

/// Whom a change to some files, folders or albums reaches outside of this home.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Reach {
    /// Names of the homes that some of them belong to.
    pub owners: Vec<String>,
    /// Names of the homes that see some of them, and “anyone with the link”.
    pub seen_by: Vec<String>,
}

/// What another home wants to be different about a file.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct LentChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Another folder in the same shared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LentFolder {
    pub parent: Uuid,
    pub name: String,
}

/// What another home says about a file that it adds. The content follows.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LentUpload {
    /// The folder. Without one it goes into the album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Uuid>,
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<Timestamp>,
    /// Set if this is new content for a file that exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Uuid>,
    /// What that one held when the person began to change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<hub_protocol::Bytes>,
    /// What happens if there is one of this name in the folder. An older home adds it beside that one.
    #[serde(default, skip_serializing_if = "SameName::is_usual")]
    pub same_name: SameName,
}

impl Files {
    /// Whom it reaches when something is put into these folders or albums, or when these files are changed.
    pub async fn reach(&self, things: &[Uuid]) -> Result<Reach> {
        if things.is_empty() {
            return Ok(Reach::default());
        }
        let owners: Vec<Uuid> = sqlx::query_scalar(
            "select home from albums_elsewhere where id = any($1)
             union select a.home from items_elsewhere i join albums_elsewhere a on a.id = i.album where i.id = any($1)",
        )
        .bind(things)
        .fetch_all(&self.0.pool)
        .await?;
        let albums = self.0.homes.who_sees(ALBUMS).await?;
        let mut seen_by: Vec<Uuid> = self.seen_by(things).await?.into_values().flatten().collect();
        for thing in things {
            seen_by.extend(albums.get(&thing.to_string()).into_iter().flatten());
        }
        seen_by.sort_unstable();
        seen_by.dedup();
        let connected = self.0.homes.connected();
        let names = |ids: Vec<Uuid>| -> Vec<String> {
            connected.iter().filter(|home| ids.contains(&home.id)).map(|home| home.name.clone()).collect()
        };
        let mut seen_by = names(seen_by);
        if self.have_links(things).await? {
            seen_by.push("anyone with the link".into());
        }
        Ok(Reach { owners: names(owners), seen_by })
    }

    /// Whether anybody with a link sees some of these files, folders or albums.
    async fn have_links(&self, things: &[Uuid]) -> Result<bool> {
        let linked = self.0.homes.with_links().await?;
        if linked.is_empty() {
            return Ok(false);
        }
        let places = self.places_of(things).await?.into_iter().map(|(_, place, area)| (area, place));
        let mut places = places.chain(things.iter().map(|thing| (ALBUMS.to_owned(), *thing)));
        Ok(places.any(|(area, place)| linked.contains(&(area, place.to_string()))))
    }

    /// The albums a home may see.
    pub(crate) async fn lent(&self, home: Uuid) -> Result<Vec<Lent>> {
        let shared = self.0.homes.shared(home, ALBUMS).await?;
        let shared: Vec<Uuid> = shared.iter().filter_map(|id| id.parse().ok()).collect();
        self.lent_albums(&shared).await
    }

    async fn lent_albums(&self, albums: &[Uuid]) -> Result<Vec<Lent>> {
        if albums.is_empty() {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_as(
            "select a.id, a.name, md5(coalesce(string_agg(
                        concat_ws(' ', i.id, i.blob, i.name, i.kind, i.taken_at, i.motion, p.source is not null),
                        ',' order by i.id) filter (where i.id is not null), '') || coalesce(' ' || a.cover, '')) as version
             from albums a left join album_items ai on ai.album = a.id
             left join items i on i.id = ai.item and i.trashed_at is null and (i.stack is null or i.stack = i.id
                 or not exists (select from album_items best where best.album = a.id and best.item = i.stack))
             left join previews p on p.source = i.blob and p.size = 'small'
             where a.id = any($1) group by a.id order by a.id",
        )
        .bind(albums)
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Somebody who came for something that is shared with them. For everything else, there is nothing here.
    pub(crate) async fn guest(&self, who: Outsider, thing: Uuid) -> Result<Guest> {
        let found: Option<(Uuid, String)> = sqlx::query_as(
            "select audience, $2 from albums where id = $1
             union all select coalesce(s.audience, a.id), s.area from sets s, audiences a where s.id = $1 and a.owner is null
             union all select audience, $3 from items where id = $1 and trashed_at is null",
        )
        .bind(thing)
        .bind(ALBUMS)
        .bind(FILES)
        .fetch_optional(&self.0.pool)
        .await?;
        let (audience, area) = found.ok_or(FilesError::NotFound)?;
        let item = thing.to_string();
        let mut can_edit = false;
        if area == ALBUMS || area == FILES {
            let given = self.0.homes.given(who, &area, &item).await?.ok_or(FilesError::NotFound)?;
            // It may have moved to where whoever shared it does not see it, only a moment ago.
            let sharer = self.viewer(given.by.account, given.by.person, false).await?;
            if !sharer.audiences().contains(&audience) {
                return Err(FilesError::NotFound);
            }
            can_edit = given.access == Access::Edit;
        } else {
            // What people share with a home in another way, such as a post, has no link.
            let Outsider::Home(home) = who else { return Err(FilesError::NotFound) };
            if !self.0.homes.may(home, &area, &item).await? {
                return Err(FilesError::NotFound);
            }
        }
        Ok(Guest { viewer: Viewer::guest(audience), can_edit, thing, area })
    }

    async fn editing_guest(&self, home: Uuid, thing: Uuid) -> Result<Guest> {
        let guest = self.guest(Outsider::Home(home), thing).await?;
        if guest.can_edit { Ok(guest) } else { Err(ONLY_LOOK) }
    }

    pub(crate) async fn lent_photos(&self, who: Outsider, album: Uuid, after: i64) -> Result<List<LentPhoto>> {
        let guest = self.guest(who, album).await?;
        let items = self.items_of_album(&guest.viewer, album, after).await?;
        let cover: Option<Uuid> = sqlx::query_scalar(
            "select coalesce(i.stack, i.id) from albums a join items i on i.id = a.cover where a.id = $1",
        )
        .bind(album)
        .fetch_optional(&self.0.pool)
        .await?;
        self.gave(who, &guest, Gave::ItsState);
        let mut page = page(items, after, &guest.viewer);
        for photo in &mut page.items {
            photo.is_cover = Some(photo.id) == cover;
        }
        Ok(page)
    }

    fn gave(&self, who: Outsider, guest: &Guest, what: Gave) {
        self.0.homes.gave(who, &guest.area, &guest.thing.to_string(), what);
    }

    /// The same as [`Self::lent_file`], for somebody who gets what is in the file or how it looks.
    pub(crate) async fn lent_content(&self, who: Outsider, thing: Uuid, file: Uuid) -> Result<(Guest, Item)> {
        let (guest, item) = self.lent_file(who, thing, file).await?;
        self.gave(who, &guest, Gave::File(file, content_of(&item.kind)));
        Ok((guest, item))
    }

    /// Something in what is shared with somebody, and who may look at it.
    pub(crate) async fn lent_file(&self, who: Outsider, thing: Uuid, file: Uuid) -> Result<(Guest, Item)> {
        let guest = self.guest(who, thing).await?;
        let item = self.item_for(&guest, file).await?;
        Ok((guest, item))
    }

    async fn item_for(&self, guest: &Guest, file: Uuid) -> Result<Item> {
        const IN_ALBUM: &str = items!(
            "where i.id = $2 and i.trashed_at is null
               and (i.audience = $3 and exists (select from album_items where album = $1 and item = i.id)
                    or exists (select from set_items si join audiences a on a.id = i.audience
                               where si.set_id = $1 and si.item = i.id and (a.id = $3 or a.owner is null)))"
        );
        const IN_FOLDER: &str = items!(
            "where i.id = $2 and i.audience = $3 and i.trashed_at is null
               and i.kind in ('folder', 'photo', 'video', 'file')
               and exists (with recursive up as (
                       select id, parent from items where id = $2
                       union select o.id, o.parent from items o join up on o.id = up.parent
                   ) select from up where up.id = $1)"
        );
        let item: Option<Item> = sqlx::query_as(if guest.area == FILES { IN_FOLDER } else { IN_ALBUM })
            .bind(guest.thing)
            .bind(file)
            .bind(guest.viewer.audience(Audience::Home)?)
            .fetch_optional(&self.0.pool)
            .await?;
        item.ok_or(FilesError::NotFound)
    }

    /// What is in a folder that is shared with somebody, or in one of the folders in there.
    pub(crate) async fn lent_inside(
        &self,
        who: Outsider,
        thing: Uuid,
        folder: Uuid,
        after: i64,
    ) -> Result<List<LentPhoto>> {
        let (guest, item) = self.lent_file(who, thing, folder).await?;
        if item.kind != "folder" {
            return Err(FilesError::NotFound);
        }
        let inside = self.items_in(&guest.viewer, Audience::Home, Some(folder), after).await?;
        self.gave(who, &guest, Gave::ItsState);
        Ok(page(inside, after, &guest.viewer))
    }

    // What they change

    pub(crate) async fn lent_change(
        &self,
        home: Uuid,
        thing: Uuid,
        file: Uuid,
        change: LentChange,
    ) -> Result<LentPhoto> {
        let guest = self.editing_guest(home, thing).await?;
        self.inner_item(&guest, file).await?;
        let mut move_to = None;
        if let Some(parent) = change.parent {
            self.item_for(&guest, parent).await?;
            move_to = Some(Destination { space: Audience::Home, parent: Some(parent) });
        }
        let change = ChangeFile { name: change.name, move_to, ..ChangeFile::default() };
        self.change(&guest.viewer, file, change).await?;
        Ok(LentPhoto::new(self.item(&guest.viewer, file).await?, &guest.viewer))
    }

    /// Something in a shared folder. That one itself stays as it is: it has another name and place for everybody.
    async fn inner_item(&self, guest: &Guest, file: Uuid) -> Result<Item> {
        if guest.area == FILES && file == guest.thing {
            return Err(FilesError::NotAllowed("Only the home it belongs to can do this"));
        }
        self.item_for(guest, file).await
    }

    /// Takes a photo out of an album, where it was only one of many. Out of a folder, a file goes to the trash.
    pub(crate) async fn lent_remove(&self, home: Uuid, thing: Uuid, file: Uuid) -> Result<()> {
        let guest = self.editing_guest(home, thing).await?;
        self.inner_item(&guest, file).await?;
        if guest.area == FILES {
            self.move_to_trash(&guest.viewer, file, None, false).await
        } else {
            self.remove_from_album(&guest.viewer, thing, file).await
        }
    }

    pub(crate) async fn lent_folder(&self, home: Uuid, thing: Uuid, folder: LentFolder) -> Result<LentPhoto> {
        let guest = self.editing_guest(home, thing).await?;
        if guest.area != FILES || self.item_for(&guest, folder.parent).await?.kind != "folder" {
            return Err(FilesError::NotFound);
        }
        let new = NewFolder {
            space: Audience::Home,
            parent: Some(folder.parent),
            name: folder.name,
            keep_out_of_photos: false,
        };
        let made = self.create_folder(&guest.viewer, new).await?;
        Ok(LentPhoto::new(self.item(&guest.viewer, made.id).await?, &guest.viewer))
    }

    /// Adds a file to a folder or a photo to an album, or gives a file new content.
    pub(crate) async fn lent_upload<E: std::fmt::Display>(
        &self,
        home: &FromHome,
        thing: Uuid,
        new: LentUpload,
        content: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<LentPhoto> {
        let guest = self.editing_guest(home.id, thing).await?;
        let viewer = guest.viewer.clone().handing_on();
        let mut parent = new.parent;
        let mut replaces = None;
        if let Some(file) = new.replaces {
            let item = self.item_for(&guest, file).await?;
            if guest.area != FILES || item.kind == "folder" {
                return Err(FilesError::NotFound);
            }
            replaces = Some(Replaces { file, content: new.was.ok_or(FilesError::Conflict)? });
        } else if guest.area == FILES {
            let parent = parent.ok_or(FilesError::NotFound)?;
            if self.item_for(&guest, parent).await?.kind != "folder" {
                return Err(FilesError::NotFound);
            }
        } else {
            if !matches!(hub_media::kind(&new.mime, &new.name).0, FileKind::Photo | FileKind::Video) {
                return Err(FilesError::BadRequest("Albums can only contain photos and videos".into()));
            }
            parent = Some(self.folder_from(&guest.viewer, home).await?);
        }
        let upload = NewUpload {
            space: Audience::Home,
            parent,
            name: new.name,
            mime: new.mime,
            size: new.size,
            content: Vec::new().into(),
            modified_at: new.modified_at,
            replaces,
            history: None,
            unsorted: false,
            same_name: new.same_name,
        };
        let file = self.take_in(&viewer, upload, content).await?;
        if guest.area != FILES {
            // Somebody may add the same photo twice.
            let there: Option<Uuid> = sqlx::query_scalar(
                "select i.id from album_items ai join items i on i.id = ai.item
                 where ai.album = $1 and i.trashed_at is null and i.id <> $2
                   and i.blob = (select blob from items where id = $2) limit 1",
            )
            .bind(thing)
            .bind(file)
            .fetch_optional(&self.0.pool)
            .await?;
            if let Some(there) = there {
                sqlx::query("delete from items where id = $1").bind(file).execute(&self.0.pool).await?;
                return Ok(LentPhoto::new(self.item(&guest.viewer, there).await?, &guest.viewer));
            }
            self.add_to_album(&guest.viewer, thing, file).await?;
        }
        Ok(LentPhoto::new(self.item(&guest.viewer, file).await?, &guest.viewer))
    }

    /// Keeps something that arrives in one go.
    pub(crate) async fn take_in<E: std::fmt::Display>(
        &self,
        viewer: &Viewer,
        mut new: NewUpload,
        content: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<Uuid> {
        let size = new.size;
        self.settle_name(viewer, &mut new).await?;
        let (upload, _) = self.open_upload(viewer, new).await?;
        let kept = match self.receive(viewer, upload, 0, content).await {
            Ok(arrived) if arrived == size => self.keep_upload(viewer, upload, None).await,
            Ok(_) => Err(FilesError::BadRequest("Not all of the file arrived".into())),
            Err(error) => Err(error),
        };
        if kept.is_err() {
            let _ = self.cancel_upload(viewer, upload).await;
        }
        kept
    }

    /// Where the photos go that people of another home add to albums here.
    async fn folder_from(&self, viewer: &Viewer, home: &FromHome) -> Result<Uuid> {
        let audience = viewer.audience(Audience::Home)?;
        let known: Option<Uuid> = sqlx::query_scalar(
            "select f.folder from folders_from f join items i on i.id = f.folder
             where f.home = $1 and f.audience = $2 and i.audience = $2 and i.trashed_at is null",
        )
        .bind(home.id)
        .bind(audience)
        .fetch_optional(&self.0.pool)
        .await?;
        if let Some(known) = known {
            return Ok(known);
        }
        let name = format!("From {}", home.name);
        let new = NewFolder { space: Audience::Home, parent: None, name, keep_out_of_photos: false };
        let folder = self.create_folder(viewer, new).await?.id;
        // Two photos can arrive at the same time.
        let kept: Uuid = sqlx::query_scalar(
            "insert into folders_from (home, audience, folder) values ($1, $2, $3)
             on conflict (home, audience) do update set folder = case
                 when exists (select from items i where i.id = folders_from.folder and i.audience = $2
                              and i.trashed_at is null)
                 then folders_from.folder else excluded.folder end
             returning folder",
        )
        .bind(home.id)
        .bind(audience)
        .bind(folder)
        .fetch_one(&self.0.pool)
        .await?;
        if kept != folder {
            sqlx::query("delete from items where id = $1").bind(folder).execute(&self.0.pool).await?;
        }
        Ok(kept)
    }

    // Without where it was

    /// Part of the content of a file, without where it was taken.
    pub(crate) async fn unplaced(&self, viewer: &Viewer, id: Uuid, range: Range<u64>) -> Result<ByteStream> {
        let blob = self.item(viewer, id).await?.blob.ok_or(FilesError::NotFound)?;
        let Some(blots) = self.blots(&blob).await? else {
            return Err(FilesError::NotAllowed(MAY_SAY_WHERE));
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

    async fn blots(&self, blob: &[u8]) -> Result<Option<Vec<Blot>>> {
        let known: Option<Option<Vec<i64>>> = sqlx::query_scalar("select blots from blots where blob = $1")
            .bind(blob)
            .fetch_optional(&self.0.pool)
            .await?;
        if let Some(known) = known {
            return Ok(known.map(|numbers| numbers.as_chunks::<3>().0.iter().map(read_blot).collect()));
        }
        let (audience, len): (Uuid, i64) =
            sqlx::query_as("select audience, len from blobs where id = $1").bind(blob).fetch_one(&self.0.pool).await?;
        let reader = self.reader_of(blob, audience, len).await?;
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
}

/// The next one begins after everything up to the end of this one.
fn page(items: Vec<Item>, after: i64, viewer: &Viewer) -> List<LentPhoto> {
    let count = items.len() as i64;
    let next = (count >= PAGE).then(|| (after.max(0) + count).to_string());
    List { items: items.into_iter().map(|item| LentPhoto::new(item, viewer)).collect(), next }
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
