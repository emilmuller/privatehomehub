//! Files as a drive (WebDAV, RFC 4918), for Windows Explorer, Finder, file managers on phones, apps that upload new
//! photos on their own, and everything else that can open a network drive.
//!
//! At the top are the files and the photos of everyone, and if the app may see what is private, those of the person and
//! those of each circle they are in.
//! Photos that are in no folder are sorted by month. What is changed here is changed everywhere, and nothing is lost:
//! deleted files and replaced versions go to the trash.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    io::SeekFrom,
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    Router,
    body::Body,
    extract::{FromRef, Request, State},
    http::{HeaderValue, StatusCode, header::CONTENT_SECURITY_POLICY},
    response::Response,
    routing::any,
};
use bytes::{Buf, Bytes, BytesMut};
use dav_server::{
    DavConfig, DavMethodSet,
    davpath::DavPath,
    fs::{
        DavDirEntry, DavFile, DavFileSystem, DavMetaData, DavProp, FsError, FsFuture, FsResult, FsStream, OpenOptions,
        ReadDirMeta,
    },
    ls::{DavLock, DavLockSystem, LsFuture},
    memls::MemLs,
};
use futures::TryStreamExt;
use hub_blobs::ByteStream;
use hub_protocol::{Audience, Destination, FileKind, NewFolder, NewUpload, SameName, photos_folder};
use hub_web::{ApiError, Area, Gate, OutsideApp};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use jiff_sqlx::ToSqlx;
use parking_lot::Mutex;
use uuid::Uuid;
use xmltree::Element;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, blob_id, clean_file_name, items},
    versions::{Replaced, keep_version},
};

pub const AREA: Area = Area {
    id: "files",
    name: "Files and photos",
    about: "Folders, documents, photos and videos",
    can_write: true,
    path: Some("/files/"),
};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    files: Files,
}

/// For apps from elsewhere.
pub fn outside_router(gate: Gate, files: Files) -> Router {
    Router::new()
        .route("/files", any(serve))
        .route("/files/", any(serve))
        .route("/files/{*path}", any(serve))
        .with_state(RouterState { gate, files })
}

async fn serve(State(files): State<Files>, app: OutsideApp, request: Request) -> Result<Response, ApiError> {
    let me = app.may(AREA.read())?;
    let methods = if app.may(AREA.write()).is_ok() { DavMethodSet::WEBDAV_RW } else { DavMethodSet::WEBDAV_RO };
    if !matches!(request.method().as_str(), "GET" | "HEAD" | "OPTIONS" | "PROPFIND") {
        app.may(AREA.write())?;
    }
    let viewer = files.viewer(me.user_id, me.person_id, false).await?;
    let tops = tops(&files, &viewer, me.private).await?;
    let locks = Locks::of(&files, &tops);
    let mut drive = Drive { files, me: viewer, tops, notes: false };
    drive.notes = match request.method().as_str() {
        "PROPPATCH" => true,
        "PROPFIND" => drive.has_notes().await?,
        _ => false,
    };
    let drive = DavConfig::new()
        .strip_prefix("/files")
        .filesystem(Box::new(drive))
        .locksystem(Box::new(locks))
        .principal(me.app_id.to_string())
        .methods(methods)
        // Also opens in any browser.
        .autoindex(true)
        .build_handler();
    let mut response = drive.handle(request).await.map(Body::new);
    // A page that somebody put here must not act for whoever opens it.
    let policy = HeaderValue::from_static("sandbox; default-src 'none'; img-src 'self'; style-src 'unsafe-inline'");
    response.headers_mut().insert(CONTENT_SECURITY_POLICY, policy);
    Ok(response)
}

/// What all connected drives have in common. It is about programs that are open right now, so nothing here outlives
/// the hub.
#[derive(Default)]
pub(crate) struct Shared {
    /// One for each audience.
    locks: Mutex<HashMap<Uuid, Box<MemLs>>>,
    clutter: Mutex<HashMap<(Folder, String), Clutter>>,
}

impl Shared {
    fn locks_of(&self, audience: Uuid) -> Box<MemLs> {
        self.locks.lock().entry(audience).or_insert_with(MemLs::new).clone()
    }

    fn clutter(&self) -> parking_lot::MutexGuard<'_, HashMap<(Folder, String), Clutter>> {
        self.clutter.lock()
    }
}

/// Notes that computers leave for themselves in every folder they open. Refusing them would make some programs give
/// up, and keeping them would fill the household's folders with things nobody put there. So they are only remembered.
#[derive(Clone, Debug)]
struct Clutter {
    content: Bytes,
    at: SystemTime,
}

const MOST_CLUTTER: usize = 2000;
const LARGEST_CLUTTER: usize = 128 * 1024;

fn is_clutter(name: &str) -> bool {
    const KNOWN: [&str; 4] = [".DS_Store", "Thumbs.db", "desktop.ini", ".localized"];
    ["._", "~$", ".~lock.", ".Spotlight-", ".Trashes", ".fseventsd"].iter().any(|start| name.starts_with(start))
        || KNOWN.iter().any(|known| known.eq_ignore_ascii_case(name))
}

// Where things are

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Folder {
    audience: Uuid,
    inside: Inside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Inside {
    /// All files that are in no folder.
    Files,
    /// The months.
    Photos,
    /// Photos that are in no folder, from the month that starts on this day.
    Month(Date),
    Folder(Uuid),
}

type Tops = Arc<[(String, Folder)]>;

/// The folders at the top, as they are called for this person. The files come first, and then the photos.
async fn tops(files: &Files, me: &Viewer, private: bool) -> Result<Tops> {
    let mut spaces = files.spaces(me).await?;
    spaces.retain(|(space, _)| private || *space == Audience::Home);
    let mut tops = Vec::with_capacity(spaces.len() * 2);
    for inside in [Inside::Files, Inside::Photos] {
        for (space, name) in &spaces {
            let name = if inside == Inside::Photos { photos_folder(name) } else { name.clone() };
            tops.push((name, Folder { audience: me.audience(*space)?, inside }));
        }
    }
    Ok(tops.into())
}

impl Inside {
    fn parent(self) -> Option<Uuid> {
        if let Self::Folder(id) = self { Some(id) } else { None }
    }
}

/// What an address leads to.
enum Place {
    Top,
    Folder(Folder, SystemTime),
    File(Box<Item>),
    Clutter(Folder, String, Clutter),
}

fn first_day(month: &str) -> Option<Date> {
    (month.len() == 7).then(|| format!("{month}-01").parse().ok()).flatten()
}

/// From the start of a month to the start of the next one.
fn span(month: Date) -> Result<(Timestamp, Timestamp)> {
    let start = |day: Date| TimeZone::UTC.to_timestamp(day.at(0, 0, 0, 0));
    let next = month.checked_add(1.month());
    next.and_then(|next| Ok((start(month)?, start(next)?))).map_err(|_| FilesError::NotFound)
}

fn moment(time: Timestamp) -> SystemTime {
    SystemTime::try_from(time).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Two things in a folder may have the same name, but not on a drive. All but the first get a mark, always the same.
fn marked(name: &str, id: Uuid) -> String {
    let id = id.simple().to_string();
    let mark = &id[id.len() - 6..];
    match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => format!("{stem} ({mark}).{ending}"),
        _ => format!("{name} ({mark})"),
    }
}

/// The name before it was [`marked`], and the mark.
fn unmarked(name: &str) -> Option<(String, &str)> {
    let (start, end) = name.rsplit_once(')')?;
    let (stem, mark) = start.rsplit_once(" (")?;
    let fits =
        mark.len() == 6 && mark.bytes().all(|b| b.is_ascii_hexdigit()) && (end.is_empty() || end.starts_with('.'));
    fits.then(|| (format!("{stem}{end}"), mark))
}

#[derive(Clone)]
struct Drive {
    files: Files,
    me: Viewer,
    tops: Tops,
    /// Whether the notes of programs matter in this request. Few programs make any, and looking for them once for
    /// every file in a folder takes a while.
    notes: bool,
}

impl Drive {
    async fn find(&self, path: &DavPath) -> Result<Place> {
        let path = std::str::from_utf8(path.as_bytes()).map_err(|_| FilesError::NotFound)?;
        let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
        let Some((top, names)) = names.split_first() else { return Ok(Place::Top) };
        let (_, mut folder) = self.tops.iter().find(|(name, _)| name == top).cloned().ok_or(FilesError::NotFound)?;
        let mut since = SystemTime::now();
        for (index, name) in names.iter().enumerate() {
            if folder.inside == Inside::Photos
                && let Some(month) = first_day(name)
            {
                folder.inside = Inside::Month(month);
                since = moment(span(month)?.0);
                continue;
            }
            let last = index + 1 == names.len();
            if last && is_clutter(name) {
                let found = self.files.0.drive.clutter().get(&(folder, name.to_string())).cloned();
                return found
                    .map(|clutter| Place::Clutter(folder, name.to_string(), clutter))
                    .ok_or(FilesError::NotFound);
            }
            let item = self.item_named(folder, name).await?.ok_or(FilesError::NotFound)?;
            if item.kind == "folder" {
                folder.inside = Inside::Folder(item.id);
                since = moment(item.added_at.to_jiff());
            } else if last {
                return Ok(Place::File(Box::new(item)));
            } else {
                return Err(FilesError::NotFound);
            }
        }
        Ok(Place::Folder(folder, since))
    }

    async fn item_named(&self, folder: Folder, name: &str) -> Result<Option<Item>> {
        let name = clean_file_name(name)?;
        if let Some(item) = self.look_up(folder, &name, "").await? {
            return Ok(Some(item));
        }
        match unmarked(&name) {
            Some((name, mark)) => self.look_up(folder, &name, mark).await,
            None => Ok(None),
        }
    }

    /// The first one with this name whose id ends in `mark`.
    async fn look_up(&self, folder: Folder, name: &str, mark: &str) -> Result<Option<Item>> {
        let month = if let Inside::Month(month) = folder.inside { Some(span(month)?) } else { None };
        // The camera knows best when a photo was taken. One that was just put into the wrong month can still be found
        // there for a while, because programs look whether it has arrived.
        Ok(sqlx::query_as(items!(
            "where i.audience = $1 and i.parent is not distinct from $2 and i.name = $3 and i.trashed_at is null
               and right(replace(i.id::text, '-', ''), length($4)) = $4
               and ($5::timestamptz is null or (i.kind in ('photo', 'video')
                    and ((i.taken_at >= $5 and i.taken_at < $6) or i.added_at > now() - interval '10 minutes')))
             order by $5::timestamptz is not null and not (i.taken_at >= $5 and i.taken_at < $6), i.added_at, i.id
             limit 1"
        ))
        .bind(folder.audience)
        .bind(folder.inside.parent())
        .bind(name)
        .bind(mark)
        .bind(month.map(|(from, _)| from.to_sqlx()))
        .bind(month.map(|(_, to)| to.to_sqlx()))
        .fetch_optional(&self.files.0.pool)
        .await?)
    }

    async fn entries(&self, path: &DavPath) -> Result<Vec<Entry>> {
        let folder = match self.find(path).await? {
            Place::Top => {
                return Ok(self.tops.iter().map(|(name, _)| Entry::folder(name.clone(), SystemTime::now())).collect());
            }
            Place::Folder(folder, _) => folder,
            _ => return Err(FilesError::NotFound),
        };
        let pool = &self.files.0.pool;
        let mut entries = Vec::new();
        let found: Vec<Item> = match folder.inside {
            Inside::Photos => {
                let months: Vec<String> = sqlx::query_scalar(
                    "select distinct to_char(taken_at at time zone 'UTC', 'YYYY-MM') from items
                     where audience = $1 and parent is null and kind in ('photo', 'video') and trashed_at is null
                     order by 1",
                )
                .bind(folder.audience)
                .fetch_all(pool)
                .await?;
                for month in months {
                    if let Some(day) = first_day(&month) {
                        entries.push(Entry::folder(month, moment(span(day)?.0)));
                    }
                }
                vec![]
            }
            Inside::Month(month) => {
                let (from, to) = span(month)?;
                sqlx::query_as(items!(
                    "where i.audience = $1 and i.parent is null and i.kind in ('photo', 'video')
                       and i.trashed_at is null and i.taken_at >= $2 and i.taken_at < $3 order by i.added_at, i.id"
                ))
                .bind(folder.audience)
                .bind(from.to_sqlx())
                .bind(to.to_sqlx())
                .fetch_all(pool)
                .await?
            }
            Inside::Files | Inside::Folder(_) => {
                sqlx::query_as(items!(
                    "where i.audience = $1 and i.parent is not distinct from $2 and i.trashed_at is null
                       and (i.parent is not null or i.kind not in ('photo', 'video')) order by i.added_at, i.id"
                ))
                .bind(folder.audience)
                .bind(folder.inside.parent())
                .fetch_all(pool)
                .await?
            }
        };
        let mut taken = HashSet::new();
        entries.extend(found.into_iter().map(|item| {
            let first = taken.insert(item.name.clone());
            Entry {
                name: if first { item.name.clone() } else { marked(&item.name, item.id) },
                about: About::item(&item),
            }
        }));
        let clutter = self.files.0.drive.clutter();
        entries.extend(
            clutter
                .iter()
                .filter(|((there, _), _)| *there == folder)
                .map(|((_, name), clutter)| Entry { name: name.clone(), about: About::clutter(clutter) }),
        );
        Ok(entries)
    }

    /// Where something new goes: the folder it is put into, and its name.
    async fn target(&self, path: &DavPath) -> Result<(Folder, String)> {
        let text = std::str::from_utf8(path.as_bytes()).map_err(|_| FilesError::NotFound)?;
        let name = text.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
        match self.find(&path.parent()).await? {
            Place::Folder(folder, _) => Ok((folder, name)),
            Place::Top => Err(FilesError::NotAllowed("There isn't enough space here")),
            _ => Err(FilesError::NotFound),
        }
    }

    fn destination(&self, folder: Folder) -> Destination {
        Destination { space: self.me.space(folder.audience), parent: folder.inside.parent() }
    }

    /// Photos have no folders of their own, and nothing but photos belongs there.
    fn fits(&self, folder: Folder, name: &str, is_folder: bool) -> Result<()> {
        let is_photo = !is_folder && matches!(hub_media::kind("", name).0, FileKind::Photo | FileKind::Video);
        match folder.inside {
            Inside::Photos | Inside::Month(_) if !is_photo => {
                Err(FilesError::NotAllowed("Only photos and videos can be added here"))
            }
            _ => Ok(()),
        }
    }

    async fn write(&self, path: &DavPath, options: OpenOptions) -> Result<Box<dyn DavFile>> {
        let (folder, name) = self.target(path).await?;
        if is_clutter(&name) {
            let writing = WritingClutter { drive: self.clone(), folder, name, content: BytesMut::new() };
            return Ok(Box::new(writing));
        }
        self.fits(folder, &name, false)?;
        let old = match self.find(path).await {
            // Cameras start counting again at some point. A photo with the same name from another month is another one.
            Ok(Place::File(old)) if !self.is_elsewhere(folder, &old)? || old.len == Some(0) => Some(old),
            Ok(Place::File(..)) | Err(FilesError::NotFound) => None,
            Ok(_) => return Err(FilesError::BadRequest("This is a folder".into())),
            Err(error) => return Err(error),
        };
        if options.create_new && old.is_some() {
            return Err(FilesError::BadRequest("It already exists".into()));
        }
        let to = self.destination(folder);
        let new = NewUpload {
            history: None,
            unsorted: false,
            same_name: SameName::Both,
            space: to.space,
            parent: to.parent,
            name: match &old {
                Some(old) => old.name.clone(),
                None => clean_file_name(&name)?,
            },
            mime: String::new(),
            size: options.size.unwrap_or_default(),
            content: Vec::new().into(),
            modified_at: match folder.inside {
                Inside::Month(month) => {
                    let (from, to) = span(month)?;
                    (!(from..to).contains(&Timestamp::now())).then_some(from)
                }
                _ => None,
            },
            replaces: None,
        };
        let (upload, name_there) = self.files.open_upload(&self.me, new).await?;
        let instead_of = old.map(|old| old.id);
        Ok(Box::new(Writing {
            drive: self.clone(),
            upload: Some(upload),
            name_there,
            instead_of,
            size: options.size,
            sent: 0,
            waiting: BytesMut::new(),
        }))
    }

    /// Whether a photo that was found in a month belongs to another one.
    fn is_elsewhere(&self, folder: Folder, item: &Item) -> Result<bool> {
        let Inside::Month(month) = folder.inside else { return Ok(false) };
        let (from, to) = span(month)?;
        Ok(!(from..to).contains(&item.taken_at.to_jiff()))
    }

    /// The file or folder at an address. The folders at the top always stay.
    async fn thing(&self, path: &DavPath) -> Result<Uuid> {
        match self.find(path).await? {
            Place::File(item) => Ok(item.id),
            Place::Folder(Folder { inside: Inside::Folder(id), .. }, _) => Ok(id),
            _ => Err(FilesError::NotAllowed("This folder can't be changed")),
        }
    }

    async fn remove(&self, path: &DavPath) -> Result<()> {
        if let Place::Clutter(folder, name, _) = self.find(path).await? {
            self.files.0.drive.clutter().remove(&(folder, name));
            return Ok(());
        }
        self.files.move_to_trash(&self.me, self.thing(path).await?, None, false).await
    }

    async fn rename(&self, from: &DavPath, to: &DavPath) -> Result<()> {
        let (folder, name) = self.target(to).await?;
        let source = self.find(from).await?;
        if let Place::Clutter(old_folder, old_name, clutter) = source {
            if !is_clutter(&name) {
                return Err(FilesError::NotAllowed("This is only a placeholder and can't become a file"));
            }
            let mut all = self.files.0.drive.clutter();
            all.remove(&(old_folder, old_name));
            all.insert((folder, name), clutter);
            return Ok(());
        }
        let id = self.thing(from).await?;
        self.fits(folder, &name, matches!(source, Place::Folder(..)))?;
        let change = hub_protocol::ChangeFile {
            name: Some(name),
            move_to: Some(self.destination(folder)),
            ..Default::default()
        };
        self.files.change(&self.me, id, change).await.map(drop)
    }

    /// Many programs save by writing a new file and moving it over the old one. For people it is still the same file,
    /// with its comments, its tags and its place in albums.
    async fn replace(&self, from: &DavPath, to: &DavPath) -> Result<()> {
        if let (Place::File(new), Place::File(old)) = (self.find(from).await?, self.find(to).await?)
            && new.audience == old.audience
            && new.id != old.id
            && let Some(blob) = &new.blob
        {
            let mut tx = self.files.0.pool.begin().await?;
            keep_version(&mut tx, old.id, blob_id(blob)?, Replaced::Saved).await?;
            sqlx::query(
                "update items old set blob = new.blob, width = new.width, height = new.height, seconds = new.seconds,
                     taken_at = case when old.kind in ('photo', 'video') then old.taken_at else new.taken_at end,
                     edited_at = case when old.kind in ('photo', 'video') then now() else new.taken_at end
                 from items new where old.id = $1 and new.id = $2",
            )
            .bind(old.id)
            .bind(new.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("delete from items where id = $1").bind(new.id).execute(&mut *tx).await?;
            tx.commit().await?;
            self.files.home_changed();
            return Ok(());
        }
        if self.thing(from).await? == self.thing(to).await? {
            return Ok(());
        }
        self.remove(to).await?;
        self.rename(from, to).await
    }

    async fn copy(&self, from: &DavPath, to: &DavPath) -> Result<()> {
        let (folder, name) = self.target(to).await?;
        let source = self.find(from).await?;
        if matches!(source, Place::Clutter(..)) || is_clutter(&name) {
            return Ok(());
        }
        self.fits(folder, &name, matches!(source, Place::Folder(..)))?;
        let id = self.thing(from).await?;
        self.files.copy(&self.me, id, self.destination(folder), &name).await.map(drop)
    }

    async fn create_folder(&self, path: &DavPath) -> Result<()> {
        let (folder, name) = self.target(path).await?;
        self.fits(folder, &name, true)?;
        let to = self.destination(folder);
        let new = NewFolder { space: to.space, parent: to.parent, name, keep_out_of_photos: false };
        self.files.create_folder(&self.me, new).await.map(drop)
    }

    async fn set_modified(&self, path: &DavPath, time: SystemTime) -> Result<()> {
        let Place::File(item) = self.find(path).await? else { return Ok(()) };
        let time = Timestamp::try_from(time).map_err(|_| FilesError::BadRequest("This time is invalid".into()))?;
        // For a photo it only counts if the camera did not write down when it was taken, which shows as the moment it
        // arrived. If somebody has put it into a month, it is from the start of that month until here, and stays in it.
        sqlx::query(
            "update items i set taken_at = case when is_unknown then $2 else taken_at end,
                 edited_at = case when edited_at is not null then $2 end
             from (select id, kind = 'file' or taken_at between added_at - interval '1 minute'
                                                            and added_at + interval '1 minute'
                              or taken_at = date_trunc('month', $2, 'UTC') as is_unknown
                   from items where id = $1) o
             where i.id = o.id and (is_unknown or edited_at is not null)",
        )
        .bind(item.id)
        .bind(time.to_sqlx())
        .execute(&self.files.0.pool)
        .await?;
        Ok(())
    }

    async fn has_notes(&self) -> Result<bool> {
        let any = "select exists (select from drive_notes n join items i on i.id = n.item where i.audience = any($1))";
        Ok(sqlx::query_scalar(any).bind(self.me.audiences()).fetch_one(&self.files.0.pool).await?)
    }

    /// Every note is a property, set or taken away. Either all of it happens or nothing.
    async fn change_notes(&self, path: &DavPath, changes: &[(bool, DavProp)]) -> Result<()> {
        let item = self.thing(path).await?;
        let mut tx = self.files.0.pool.begin().await?;
        for (set, prop) in changes {
            let (namespace, xml) = (prop.namespace.as_deref().unwrap_or_default(), prop.xml.as_deref());
            let query = match set {
                true => {
                    "insert into drive_notes (item, namespace, name, xml) values ($1, $2, $3, $4)
                     on conflict (item, namespace, name) do update set xml = excluded.xml"
                }
                false => "delete from drive_notes where item = $1 and namespace = $2 and name = $3 and $4 is not null",
            };
            let xml = xml.unwrap_or_default();
            sqlx::query(query).bind(item).bind(namespace).bind(&prop.name).bind(xml).execute(&mut *tx).await?;
        }
        let many: bool = sqlx::query_scalar("select count(*) > 100 from drive_notes where item = $1")
            .bind(item)
            .fetch_one(&mut *tx)
            .await?;
        if many {
            return Err(FilesError::NotAllowed("There are too many notes about this file"));
        }
        tx.commit().await?;
        Ok(())
    }

    async fn notes(&self, path: &DavPath, one: Option<&DavProp>) -> Result<Vec<DavProp>> {
        let item = match self.find(path).await? {
            Place::File(item) => item.id,
            Place::Folder(Folder { inside: Inside::Folder(id), .. }, _) => id,
            _ => return Ok(vec![]),
        };
        let notes: Vec<(String, String, Vec<u8>)> = sqlx::query_as(
            "select namespace, name, xml from drive_notes
             where item = $1 and ($2::text is null or (name = $2 and namespace = $3)) order by namespace, name",
        )
        .bind(item)
        .bind(one.map(|prop| prop.name.as_str()))
        .bind(one.map(|prop| prop.namespace.as_deref().unwrap_or_default()))
        .fetch_all(&self.files.0.pool)
        .await?;
        let note = |(namespace, name, xml): (String, String, Vec<u8>)| DavProp {
            name,
            prefix: None,
            namespace: (!namespace.is_empty()).then_some(namespace),
            xml: Some(xml),
        };
        Ok(notes.into_iter().map(note).collect())
    }

    async fn used(&self) -> Result<u64> {
        let used: i64 = sqlx::query_scalar("select coalesce(sum(len), 0)::bigint from blobs where audience = any($1)")
            .bind(self.tops.iter().map(|(_, folder)| folder.audience).collect::<Vec<_>>())
            .fetch_one(&self.files.0.pool)
            .await?;
        Ok(used as u64)
    }
}

fn refuse(error: FilesError) -> FsError {
    match error {
        FilesError::NotFound => FsError::NotFound,
        FilesError::NotAllowed(_) => FsError::Forbidden,
        FilesError::BadRequest(_) => FsError::Forbidden,
        other => {
            tracing::error!("A drive could not be served: {other}");
            FsError::GeneralFailure
        }
    }
}

/// Runs to the end even if the program hangs up in the middle.
async fn finish<T: Send + 'static>(work: impl Future<Output = Result<T>> + Send + 'static) -> FsResult<T> {
    tokio::spawn(work).await.map_err(|_| FsError::GeneralFailure)?.map_err(refuse)
}

/// Lets a method of [`Drive`] finish on its own.
macro_rules! finish {
    ($self:ident.$method:ident($($path:ident),*)) => {{
        let (drive, $($path),*) = ($self.clone(), $($path.clone()),*);
        Box::pin(finish(async move { drive.$method($(&$path),*).await }))
    }};
}

impl DavFileSystem for Drive {
    fn open<'a>(&'a self, path: &'a DavPath, options: OpenOptions) -> FsFuture<'a, Box<dyn DavFile>> {
        Box::pin(async move {
            if options.write {
                // Files are sealed as a whole, so nobody can change a piece in the middle.
                if !options.truncate && !options.create_new && self.find(path).await.is_ok() {
                    return Err(FsError::NotImplemented);
                }
                return self.write(path, options).await.map_err(refuse);
            }
            match self.find(path).await.map_err(refuse)? {
                Place::File(item) => Ok(Box::new(Reading {
                    drive: self.clone(),
                    id: item.id,
                    about: About::item(&item),
                    at: 0,
                    stream: Mutex::new(None),
                    waiting: Bytes::new(),
                }) as Box<dyn DavFile>),
                Place::Clutter(_, _, clutter) => {
                    Ok(Box::new(ReadingClutter { about: About::clutter(&clutter), content: clutter.content, at: 0 })
                        as _)
                }
                _ => Err(FsError::Forbidden),
            }
        })
    }

    fn read_dir<'a>(&'a self, path: &'a DavPath, _: ReadDirMeta) -> FsFuture<'a, FsStream<Box<dyn DavDirEntry>>> {
        Box::pin(async move {
            let entries = self.entries(path).await.map_err(refuse)?;
            let entries = entries.into_iter().map(|entry| Ok(Box::new(entry) as Box<dyn DavDirEntry>));
            Ok(Box::pin(futures::stream::iter(entries)) as FsStream<_>)
        })
    }

    fn metadata<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, Box<dyn DavMetaData>> {
        Box::pin(async move {
            Ok(Box::new(match self.find(path).await.map_err(refuse)? {
                Place::Top => About::folder(SystemTime::now()),
                Place::Folder(_, since) => About::folder(since),
                Place::File(item) => About::item(&item),
                Place::Clutter(_, _, clutter) => About::clutter(&clutter),
            }) as Box<dyn DavMetaData>)
        })
    }

    fn symlink_metadata<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, Box<dyn DavMetaData>> {
        self.metadata(path)
    }

    fn create_dir<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        Box::pin(async move {
            if self.find(path).await.is_ok() {
                return Err(FsError::Exists);
            }
            finish!(self.create_folder(path)).await
        })
    }

    fn remove_dir<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.remove(path))
    }

    fn remove_file<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.remove(path))
    }

    fn remove_tree<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.remove(path))
    }

    fn rename<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.rename(from, to))
    }

    fn rename_replace<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.replace(from, to))
    }

    fn copy<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.copy(from, to))
    }

    fn copy_tree<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        finish!(self.copy(from, to))
    }

    fn set_modified<'a>(&'a self, path: &'a DavPath, time: SystemTime) -> FsFuture<'a, ()> {
        Box::pin(async move { self.set_modified(path, time).await.map_err(refuse) })
    }

    fn have_props<'a>(&'a self, _: &'a DavPath) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(std::future::ready(self.notes))
    }

    fn patch_props<'a>(
        &'a self,
        path: &'a DavPath,
        changes: Vec<(bool, DavProp)>,
    ) -> FsFuture<'a, Vec<(StatusCode, DavProp)>> {
        Box::pin(async move {
            self.change_notes(path, &changes).await.map_err(refuse)?;
            Ok(changes.into_iter().map(|(_, prop)| (StatusCode::OK, prop)).collect())
        })
    }

    fn get_props<'a>(&'a self, path: &'a DavPath, _: bool) -> FsFuture<'a, Vec<DavProp>> {
        Box::pin(async move { self.notes(path, None).await.map_err(refuse) })
    }

    fn get_prop<'a>(&'a self, path: &'a DavPath, prop: DavProp) -> FsFuture<'a, Vec<u8>> {
        Box::pin(async move {
            let found = self.notes(path, Some(&prop)).await.map_err(refuse)?;
            found.into_iter().next().and_then(|prop| prop.xml).ok_or(FsError::NotFound)
        })
    }

    fn get_quota(&self) -> FsFuture<'_, (u64, Option<u64>)> {
        Box::pin(async move { Ok((self.used().await.map_err(refuse)?, None)) })
    }
}

/// What programs are told about a file or folder.
#[derive(Clone, Debug)]
struct About {
    folder: bool,
    len: u64,
    modified: SystemTime,
    created: SystemTime,
    /// Changes when the content does.
    version: Option<String>,
}

impl About {
    fn folder(since: SystemTime) -> Self {
        Self { folder: true, len: 0, modified: since, created: since, version: None }
    }

    fn item(item: &Item) -> Self {
        let modified = item.edited_at.unwrap_or(item.taken_at);
        let version = item.blob.as_ref().map(|blob| blob.iter().take(16).map(|b| format!("{b:02x}")).collect());
        Self {
            folder: item.kind == "folder",
            len: item.len.unwrap_or_default() as u64,
            modified: moment(modified.to_jiff()),
            created: moment(item.added_at.to_jiff()),
            version,
        }
    }

    fn clutter(clutter: &Clutter) -> Self {
        let version = clutter.at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        Self {
            folder: false,
            len: clutter.content.len() as u64,
            modified: clutter.at,
            created: clutter.at,
            version: Some(format!("{version:x}")),
        }
    }
}

impl DavMetaData for About {
    fn len(&self) -> u64 {
        self.len
    }

    fn modified(&self) -> FsResult<SystemTime> {
        Ok(self.modified)
    }

    fn created(&self) -> FsResult<SystemTime> {
        Ok(self.created)
    }

    fn is_dir(&self) -> bool {
        self.folder
    }

    fn is_symlink(&self) -> bool {
        false
    }

    fn etag(&self) -> Option<String> {
        self.version.clone()
    }
}

struct Entry {
    name: String,
    about: About,
}

impl Entry {
    fn folder(name: String, since: SystemTime) -> Self {
        Self { name, about: About::folder(since) }
    }
}

impl DavDirEntry for Entry {
    fn name(&self) -> Vec<u8> {
        self.name.clone().into_bytes()
    }

    fn metadata(&self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        Box::pin(async { Ok(Box::new(self.about.clone()) as Box<dyn DavMetaData>) })
    }
}

// Open files

fn seek(at: u64, len: u64, to: SeekFrom) -> FsResult<u64> {
    match to {
        SeekFrom::Start(at) => Some(at),
        SeekFrom::End(by) => len.checked_add_signed(by),
        SeekFrom::Current(by) => at.checked_add_signed(by),
    }
    .ok_or(FsError::GeneralFailure)
}

struct Reading {
    drive: Drive,
    id: Uuid,
    about: About,
    at: u64,
    /// Never waited for. It only lets the file be shared between threads, which nobody does.
    stream: Mutex<Option<ByteStream>>,
    waiting: Bytes,
}

impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reading({} at {})", self.id, self.at)
    }
}

impl DavFile for Reading {
    fn metadata(&mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        Box::pin(async { Ok(Box::new(self.about.clone()) as Box<dyn DavMetaData>) })
    }

    fn read_bytes(&mut self, count: usize) -> FsFuture<'_, Bytes> {
        Box::pin(async move {
            while self.waiting.is_empty() && self.at < self.about.len {
                let stream = self.stream.get_mut();
                if stream.is_none() {
                    let range = self.at..self.about.len;
                    *stream =
                        Some(self.drive.files.content(&self.drive.me, self.id, range, None).await.map_err(refuse)?);
                }
                let Some(stream) = stream else { break };
                match stream.try_next().await.map_err(|error| refuse(error.into()))? {
                    Some(bytes) => self.waiting = bytes,
                    None => break,
                }
            }
            let bytes = self.waiting.split_to(count.min(self.waiting.len()));
            self.at += bytes.len() as u64;
            Ok(bytes)
        })
    }

    fn seek(&mut self, to: SeekFrom) -> FsFuture<'_, u64> {
        Box::pin(async move {
            let at = seek(self.at, self.about.len, to)?;
            if at != self.at {
                self.at = at;
                self.stream = Mutex::new(None);
                self.waiting.clear();
            }
            Ok(at)
        })
    }

    fn write_buf(&mut self, _: Box<dyn Buf + Send>) -> FsFuture<'_, ()> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn write_bytes(&mut self, _: Bytes) -> FsFuture<'_, ()> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn flush(&mut self) -> FsFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// A file on its way in. It appears when all of it has arrived.
struct Writing {
    drive: Drive,
    /// Until it is finished.
    upload: Option<Uuid>,
    name_there: String,
    instead_of: Option<Uuid>,
    size: Option<u64>,
    sent: u64,
    waiting: BytesMut,
}

const PIECE: usize = 4 * 1024 * 1024;

impl Writing {
    async fn store(&mut self) -> FsResult<()> {
        let piece = self.waiting.split().freeze();
        let piece = futures::stream::once(async { Ok::<_, hub_blobs::Error>(piece) });
        let sent = self.drive.files.0.store.append(&self.name_there, self.sent, Box::pin(piece)).await;
        self.sent = sent.map_err(|error| refuse(error.into()))?;
        Ok(())
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        // The connection broke. What arrived is of no use, because no program knows how to continue.
        if let Some(upload) = self.upload.take() {
            let drive = self.drive.clone();
            tokio::spawn(async move { drive.files.cancel_upload(&drive.me, upload).await });
        }
    }
}

impl fmt::Debug for Writing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Writing({:?} at {})", self.upload, self.sent)
    }
}

impl DavFile for Writing {
    fn metadata(&mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        let about = About { len: self.sent, folder: false, ..About::folder(SystemTime::now()) };
        Box::pin(async { Ok(Box::new(about) as Box<dyn DavMetaData>) })
    }

    fn write_buf(&mut self, mut bytes: Box<dyn Buf + Send>) -> FsFuture<'_, ()> {
        let bytes = bytes.copy_to_bytes(bytes.remaining());
        self.write_bytes(bytes)
    }

    fn write_bytes(&mut self, bytes: Bytes) -> FsFuture<'_, ()> {
        Box::pin(async move {
            self.waiting.extend_from_slice(&bytes);
            if self.waiting.len() >= PIECE { self.store().await } else { Ok(()) }
        })
    }

    fn read_bytes(&mut self, _: usize) -> FsFuture<'_, Bytes> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn seek(&mut self, _: SeekFrom) -> FsFuture<'_, u64> {
        Box::pin(async { Err(FsError::NotImplemented) })
    }

    fn flush(&mut self) -> FsFuture<'_, ()> {
        Box::pin(async move {
            if !self.waiting.is_empty() {
                self.store().await?;
            }
            // Half a file is none.
            if self.size.is_some_and(|size| size != self.sent) {
                return Err(FsError::GeneralFailure);
            }
            let Some(upload) = self.upload.take() else { return Ok(()) };
            let (drive, instead_of) = (self.drive.clone(), self.instead_of);
            finish(async move { drive.files.keep_upload(&drive.me, upload, instead_of).await }).await.map(drop)
        })
    }
}

#[derive(Debug)]
struct ReadingClutter {
    about: About,
    content: Bytes,
    at: u64,
}

impl DavFile for ReadingClutter {
    fn metadata(&mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        Box::pin(async { Ok(Box::new(self.about.clone()) as Box<dyn DavMetaData>) })
    }

    fn read_bytes(&mut self, count: usize) -> FsFuture<'_, Bytes> {
        let from = (self.at as usize).min(self.content.len());
        let to = from.saturating_add(count).min(self.content.len());
        self.at = to as u64;
        let bytes = self.content.slice(from..to);
        Box::pin(async { Ok(bytes) })
    }

    fn seek(&mut self, to: SeekFrom) -> FsFuture<'_, u64> {
        Box::pin(async move {
            self.at = seek(self.at, self.about.len, to)?;
            Ok(self.at)
        })
    }

    fn write_buf(&mut self, _: Box<dyn Buf + Send>) -> FsFuture<'_, ()> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn write_bytes(&mut self, _: Bytes) -> FsFuture<'_, ()> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn flush(&mut self) -> FsFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

struct WritingClutter {
    drive: Drive,
    folder: Folder,
    name: String,
    content: BytesMut,
}

impl fmt::Debug for WritingClutter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WritingClutter({})", self.name)
    }
}

impl DavFile for WritingClutter {
    fn metadata(&mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        let about = About { len: self.content.len() as u64, folder: false, ..About::folder(SystemTime::now()) };
        Box::pin(async { Ok(Box::new(about) as Box<dyn DavMetaData>) })
    }

    fn write_buf(&mut self, mut bytes: Box<dyn Buf + Send>) -> FsFuture<'_, ()> {
        let bytes = bytes.copy_to_bytes(bytes.remaining());
        self.write_bytes(bytes)
    }

    fn write_bytes(&mut self, bytes: Bytes) -> FsFuture<'_, ()> {
        Box::pin(async move {
            if self.content.len() + bytes.len() > LARGEST_CLUTTER {
                return Err(FsError::TooLarge);
            }
            self.content.extend_from_slice(&bytes);
            Ok(())
        })
    }

    fn read_bytes(&mut self, _: usize) -> FsFuture<'_, Bytes> {
        Box::pin(async { Err(FsError::Forbidden) })
    }

    fn seek(&mut self, _: SeekFrom) -> FsFuture<'_, u64> {
        Box::pin(async { Err(FsError::NotImplemented) })
    }

    fn flush(&mut self) -> FsFuture<'_, ()> {
        let clutter = Clutter { content: std::mem::take(&mut self.content).freeze(), at: SystemTime::now() };
        let mut all = self.drive.files.0.drive.clutter();
        if all.len() >= MOST_CLUTTER {
            let day = Duration::from_secs(24 * 60 * 60);
            all.retain(|_, old| old.at.elapsed().is_ok_and(|age| age < day));
            if all.len() >= MOST_CLUTTER {
                all.clear();
            }
        }
        all.insert((self.folder, self.name.clone()), clutter);
        Box::pin(async { Ok(()) })
    }
}

// Locks

/// Programs lock a file while somebody edits it, so that two people do not save over each other. Each audience has locks of
/// its own, because the same address means another file for everyone.
#[derive(Clone, Debug)]
struct Locks {
    /// By the folder at the top.
    tops: Vec<(String, Box<MemLs>)>,
    /// For what is in none of them, where nothing can be.
    elsewhere: Box<MemLs>,
}

impl Locks {
    fn of(files: &Files, tops: &Tops) -> Self {
        let tops = tops.iter().map(|(name, folder)| (name.clone(), files.0.drive.locks_of(folder.audience))).collect();
        Self { tops, elsewhere: MemLs::new() }
    }

    fn at(&self, path: &DavPath) -> &MemLs {
        let first = path.as_bytes().split(|b| *b == b'/').find(|part| !part.is_empty()).unwrap_or_default();
        let top = self.tops.iter().find(|(name, _)| name.as_bytes() == first);
        top.map_or(&self.elsewhere, |(_, locks)| locks)
    }
}

impl DavLockSystem for Locks {
    fn lock(
        &self,
        path: &DavPath,
        principal: Option<&str>,
        owner: Option<&Element>,
        timeout: Option<Duration>,
        shared: bool,
        deep: bool,
    ) -> LsFuture<'_, Result<DavLock, DavLock>> {
        self.at(path).lock(path, principal, owner, timeout, shared, deep)
    }

    fn unlock(&self, path: &DavPath, token: &str) -> LsFuture<'_, Result<(), ()>> {
        self.at(path).unlock(path, token)
    }

    fn refresh(&self, path: &DavPath, token: &str, timeout: Option<Duration>) -> LsFuture<'_, Result<DavLock, ()>> {
        self.at(path).refresh(path, token, timeout)
    }

    fn check(
        &self,
        path: &DavPath,
        principal: Option<&str>,
        ignore_principal: bool,
        deep: bool,
        tokens: &[String],
    ) -> LsFuture<'_, Result<(), DavLock>> {
        self.at(path).check(path, principal, ignore_principal, deep, tokens)
    }

    fn discover(&self, path: &DavPath) -> LsFuture<'_, Vec<DavLock>> {
        self.at(path).discover(path)
    }

    fn delete(&self, path: &DavPath) -> LsFuture<'_, Result<(), ()>> {
        self.at(path).delete(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_can_be_read_back() {
        let id: Uuid = "0198c1d2-0000-7000-8000-00000abc1234".parse().unwrap();
        for name in ["Tax.pdf", "Notes", "a.b.c", ".hidden", "Trip (2)"] {
            let shown = marked(name, id);
            assert_eq!(unmarked(&shown), Some((name.to_owned(), "bc1234")), "{shown}");
        }
        assert_eq!(unmarked("Report (final).pdf"), None);
        assert_eq!(unmarked("Tax.pdf"), None);
    }

    #[test]
    fn months() {
        assert_eq!(
            first_day("2026-12").map(|day| span(day).unwrap().1.to_string()),
            Some("2027-01-01T00:00:00Z".into())
        );
        assert_eq!(first_day("2026-13"), None);
        assert_eq!(first_day("Holiday"), None);
    }
}
