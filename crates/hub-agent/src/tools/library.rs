//! Photos and files: looking through them, putting them in order and taking that back. The search finds them. Nothing here is lost for good, because
//! only people empty the trash.

use std::collections::HashMap;

use hub_attachments::key;
use hub_files::Viewer;
use hub_protocol::{
    Audience, ChangeFile, DeedKind, Destination, File, FileKind, FolderPlace, NewAlbum, NewFolder, NewTag, PhotoFacts,
    PhotoSort, Tagged,
    ai::Area,
    changes::{ChangedThing, Field, How, Said},
    renamed,
    search::Named,
};
use hub_words::{shortened, size};
use jiff::{civil::DateTime, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Place, Request, Spot, Work, capital, cut,
    open::{Asked, Opened},
    reaching_homes,
    reading::{self, about, viewer},
    sharing,
};
use crate::{account::WorksFor, backs::Back, clock, groups::Names, put_away, recorder, secrecy::Secrecy};

const MOST: usize = 200;
/// More files than that are only counted.
const MOST_LISTED: usize = 40;
/// Characters of a plan for whoever has to allow it.
const LONGEST_PLAN: usize = 4_000;
const NOT_PRIVATE: &str =
    "A chat has no private files. Use home, or the group that this chat belongs to if there is one.";

/// Where somebody means. In a chat, that is the family, or the group that the chat belongs to.
async fn space(work: &Work, place: &Place) -> Result<Spot, Failure> {
    match (place, &work.account.works_for) {
        (Place::Private, WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_)) => Err(Failure(NOT_PRIVATE.into())),
        _ => place.find(&work.account).await,
    }
}

async fn zone(work: &Work) -> Result<TimeZone, Failure> {
    Ok(clock::zone(&work.account.time_zone().await?))
}

fn secrecy(files: &[File]) -> Secrecy {
    files.iter().map(|file| file.space).collect()
}

fn lines(files: &[File], names: &Names, zone: &TimeZone) -> String {
    files.iter().map(|file| format!("- {}\n", about(file, names, zone))).collect()
}

/// "1 photo" or "3 photos".
fn many(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

/// How the files are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// What is in no folder.
    Top,
    /// Everything in its folders.
    All,
    /// All folders.
    Folders,
    /// All albums.
    Albums,
    Trash,
    /// What the hub did by itself to keep photos in order: albums it made, screenshots, papers and nearly equal photos
    /// it put aside. Each can be undone.
    Order,
}

/// How many of a list the AI has seen.
fn seen_before(asked: &Asked<'_>) -> Result<usize, Failure> {
    let after = asked.after.map_or(Ok(0), |after| after.trim().parse());
    after.map_err(|_| Failure("after is not what an earlier answer said".into()))
}

/// Up to so many of these lines with one of the words, each with who may know it, and where the rest begins. `before` are
/// left out already.
fn rows(rows: Vec<(Audience, String)>, asked: &Asked<'_>, before: usize) -> Opened {
    let words: Vec<String> = asked.find.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
    let is_meant = |line: &str| {
        let line = line.to_lowercase();
        words.is_empty() || words.iter().any(|word| line.contains(word))
    };
    let all = rows.len();
    let shown: Vec<_> = rows.into_iter().take(MOST).filter(|(_, line)| is_meant(line)).collect();
    let mut text: String = shown.iter().map(|(_, line)| format!("- {line}\n")).collect();
    if shown.is_empty() {
        text += if all == 0 && before == 0 { "It's empty.\n" } else { "Nothing there.\n" };
    }
    if all > MOST {
        text += &format!("[There are more. To go on, use after: \"{}\"]\n", before + MOST);
    }
    Opened::new(text, shown.iter().map(|(space, _)| *space).collect::<Secrecy>())
}

/// What is in a folder.
pub(super) async fn folder(
    work: &Work,
    viewer: &Viewer,
    folder: &File,
    asked: &Asked<'_>,
    zone: &TimeZone,
) -> Result<Opened, Failure> {
    let before = seen_before(asked)?;
    let names = &work.account.groups.names().await?;
    let inside = work.account.hub.files.list(viewer, folder.space, Some(folder.id), before as i64).await?;
    let inside = inside.iter().map(|file| (folder.space, about(file, names, zone))).collect();
    let mut opened = rows(inside, asked, before);
    opened.text.insert_str(0, &format!("# {}\n", about(folder, names, zone)));
    opened.secrecy = opened.secrecy.and(folder.space.into());
    Ok(opened.titled("Opening a folder", &*folder.name))
}

/// A file or folder by its name. If several have the same, the AI has to say which one.
pub(super) async fn called(work: &Work, name: &str, asked: &Asked<'_>) -> Result<Option<Opened>, Failure> {
    let zone = zone(work).await?;
    let files = work.account.hub.files.called(&viewer(work).await?, name).await?;
    match &files[..] {
        [] => Ok(None),
        [one] => reading::file(work, one.id, asked, &zone).await,
        several => {
            let shown = &several[..several.len().min(MOST_LISTED)];
            let lines = lines(shown, &work.account.groups.names().await?, &zone);
            let text =
                format!("There are {} with this name, so open the one you need by its id:\n{lines}", several.len());
            Ok(Some(Opened::new(text, secrecy(shown)).titled("Checking the files", name)))
        }
    }
}

/// What is in an album.
pub(super) async fn album(
    work: &Work,
    id: Uuid,
    asked: &Asked<'_>,
    zone: &TimeZone,
) -> Result<Option<Opened>, Failure> {
    let viewer = viewer(work).await?;
    let files = &work.account.hub.files;
    let (ours, theirs) = (files.albums(&viewer).await?, files.albums_elsewhere().await?);
    let Some(album) = ours.into_iter().chain(theirs).find(|album| album.id == id) else { return Ok(None) };
    let before = seen_before(asked)?;
    let names = &work.account.groups.names().await?;
    let inside = files.album(&viewer, id, before as i64).await?;
    let inside = inside.iter().map(|file| (file.space, about(file, names, zone))).collect();
    let mut opened = rows(inside, asked, before);
    let count = many(album.count as usize, "photo");
    opened.text.insert_str(0, &format!("# “{}” (album, {count}, id {id})\n", album.name));
    opened.secrecy = opened.secrecy.and(album.space.into());
    Ok(Some(opened.titled("Viewing an album", album.name)))
}

pub(super) async fn list(work: &Work, part: Part, asked: &Asked<'_>) -> Result<Opened, Failure> {
    let viewer = viewer(work).await?;
    if part == Part::All {
        return everything(work, &viewer, asked).await;
    }
    let zone = zone(work).await?;
    let files = &work.account.hub.files;
    let names = &work.account.groups.names().await?;
    let whose = |space: Audience| names.of(space);
    let before = seen_before(asked)?;
    let mut lines: Vec<(Audience, String)> = Vec::new();
    match part {
        Part::All => {}
        Part::Albums => {
            let albums = files.albums(&viewer).await?.into_iter().map(|album| {
                let count = many(album.count as usize, "photo");
                (album.space, format!("“{}” ({count}, {}, id {})", album.name, whose(album.space), album.id))
            });
            lines.extend(albums);
            lines.extend(files.albums_elsewhere().await?.into_iter().map(|album| {
                let count = many(album.count as usize, "photo");
                let whose = album.home.map_or_else(String::new, |home| {
                    let can = if home.can_edit { "can be changed" } else { "can't be changed" };
                    format!("belongs to the home “{}”, {can}", home.name)
                });
                (Audience::Home, format!("“{}” ({count}, {whose}, id {})", album.name, album.id))
            }));
        }
        Part::Folders => {
            let folders = files.folders(&viewer).await?;
            let mut paths: Vec<_> = folders.iter().map(|folder| (path(&folders, folder), folder)).collect();
            paths.sort_by(|a, b| a.0.cmp(&b.0));
            let line = |(path, folder): (String, &FolderPlace)| {
                let whose = match &folder.home {
                    Some(home) => format!("shared by the home “{}”", home.name),
                    None => whose(folder.space),
                };
                (folder.space, format!("{path} ({whose}, id {})", folder.id))
            };
            lines.extend(paths.into_iter().map(line));
        }
        Part::Top => {
            for (space, _) in viewer.spaces() {
                let mut seen = 0;
                loop {
                    let inside = files.list(&viewer, space, None, seen).await?;
                    seen += inside.len() as i64;
                    lines.extend(inside.iter().map(|file| (space, about(file, names, &zone))));
                    if inside.is_empty() || lines.len() > before + MOST {
                        break;
                    }
                }
            }
        }
        Part::Trash => {
            lines.extend(files.trash(&viewer).await?.iter().map(|file| (file.space, about(file, names, &zone))));
        }
        Part::Order => {
            for deed in files.deeds(&viewer).await? {
                let photos = many(deed.count as usize, "photo");
                let what = match (deed.what, &deed.name) {
                    (DeedKind::Album, Some(name)) => format!("created the album “{name}” with {photos}"),
                    (DeedKind::Album, None) => format!("created an album with {photos}"),
                    (DeedKind::Screenshots, _) => format!("moved {photos} to Screenshots"),
                    (DeedKind::Papers, _) => format!("moved {photos} to Documents"),
                    (DeedKind::Copies, _) => format!("stacked {photos} under the original, as copies"),
                    (DeedKind::Alike, _) => format!("stacked {photos} under similar, better ones"),
                };
                let day = zone.to_datetime(deed.at).date();
                let undone = if deed.undone { ", undone" } else { "" };
                let album = deed.album.map(|album| format!(", album {album}")).unwrap_or_default();
                let line = format!("{day}: {what} ({}{undone}{album}, id {})", whose(deed.space), deed.id);
                lines.push((deed.space, line));
            }
        }
    }
    lines.drain(..lines.len().min(before));
    Ok(rows(lines, asked, before))
}

/// Every file in its folder, in as few words as possible, so that hundreds of them can be put in order.
async fn everything(work: &Work, viewer: &Viewer, asked: &Asked<'_>) -> Result<Opened, Failure> {
    let zone = zone(work).await?;
    let files = &work.account.hub.files;
    let names = &work.account.groups.names().await?;
    let before = seen_before(asked)?;
    let words: Vec<String> = asked.find.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
    let is_meant = |name: &str| words.is_empty() || words.iter().any(|word| name.to_lowercase().contains(word));

    // What other homes share is not theirs to put in order.
    let folders: Vec<_> = files.folders(viewer).await?.into_iter().filter(|folder| folder.home.is_none()).collect();
    let mut places: Vec<(Audience, String, Option<Uuid>)> =
        folders.iter().map(|folder| (folder.space, path(&folders, folder), Some(folder.id))).collect();
    places.extend(viewer.spaces().map(|(space, _)| (space, String::new(), None)));
    places.sort_by_cached_key(|(space, path, _)| (names.of(*space), path.to_lowercase()));

    let (mut text, mut seen, mut at) = (String::new(), Vec::new(), 0);
    let mut rest = None;
    'places: for (space, path, folder) in places {
        let whose = names.of(space);
        let mut head = Some(match folder {
            Some(id) => format!("{path} ({whose}, folder {id})\n"),
            None => format!("In no folder ({whose})\n"),
        });
        // An empty folder is worth knowing.
        if folder.is_some() && words.is_empty() && at >= before && folder_is_empty(work, viewer, space, folder).await? {
            text += &head.take().unwrap_or_default().replace(")\n", ", empty)\n");
            seen.push(space);
        }
        let mut listed = 0;
        loop {
            let inside = files.list(viewer, space, folder, listed).await?;
            listed += inside.len() as i64;
            for file in &inside {
                if file.kind == FileKind::Folder || file.home.is_some() || !is_meant(&file.name) {
                    continue;
                }
                at += 1;
                if at <= before {
                    continue;
                }
                if text.len() > asked.room() {
                    rest = Some(at - 1);
                    break 'places;
                }
                text += &head.take().unwrap_or_default();
                let day = zone.to_datetime(file.taken_at).date();
                text += &format!("- {} ({day}, {})\n", file.name, file.id);
                seen.push(space);
            }
            if inside.is_empty() {
                break;
            }
        }
    }
    if text.is_empty() {
        text += "Nothing there.\n";
    }
    match rest {
        Some(rest) => text += &format!("[There are more. To go on, use after: \"{rest}\"]\n"),
        None => text += "[Photos and videos that are in no folder are left out. The search finds them.]\n",
    }
    Ok(Opened::new(text, seen.into_iter().collect::<Secrecy>()))
}

async fn folder_is_empty(work: &Work, viewer: &Viewer, space: Audience, folder: Option<Uuid>) -> Result<bool, Failure> {
    Ok(work.account.hub.files.list(viewer, space, folder, 0).await?.is_empty())
}

/// Their names, one per line, for whoever has to say yes.
fn listed<'a>(files: impl IntoIterator<Item = &'a File>) -> String {
    let names: Vec<&str> = files.into_iter().map(|file| &*file.name).collect();
    let more = if names.len() > 20 { format!("\nand {} more", names.len() - 20) } else { String::new() };
    names[..names.len().min(20)].join("\n") + &more
}

/// The same in one paragraph, for a plan with several steps.
fn in_a_row(files: &[File]) -> String {
    listed(files).replace("\nand ", " and ").replace('\n', ", ")
}

/// Such as "House/Insurance".
fn path(folders: &[FolderPlace], folder: &FolderPlace) -> String {
    let by_id: HashMap<Uuid, &FolderPlace> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let above = |folder: &&FolderPlace| folder.parent.and_then(|id| by_id.get(&id).copied());
    let mut names: Vec<&str> = std::iter::successors(Some(folder), above).map(|folder| &*folder.name).collect();
    names.reverse();
    names.join("/")
}

/// Files that get to someone who does not see them yet: with whom, where, and which ones.
#[derive(Default)]
struct Shared(Vec<(Spot, Option<String>, Vec<File>)>);

impl Shared {
    fn add(&mut self, work: &Work, files: &[File], to: &Spot, folder: Option<String>) {
        let news = files.iter().filter(|file| !to.may_know(&work.account, &file.space.into())).cloned();
        let news: Vec<File> = news.collect();
        if news.is_empty() {
            return;
        }
        match self.0.iter_mut().find(|(spot, there, _)| spot == to && *there == folder) {
            Some((.., files)) => files.extend(news),
            None => self.0.push((to.clone(), folder, news)),
        }
    }

    /// Asks about all of them at once, because a yes counts for the whole call.
    async fn before(self, work: &Work) -> Result<Option<Request>, Failure> {
        let account = &work.account;
        let (mut keys, mut names, mut groups) = (Vec::new(), Vec::new(), Vec::new());
        for (spot, folder, files) in &self.0 {
            let name = spot.who(account).await?;
            let key = format!("files:{}", spot.key(account));
            if !keys.contains(&key) {
                keys.push(key);
                names.push(name.clone());
            }
            groups.push((name, folder, files));
        }
        if groups.is_empty() {
            return Ok(None);
        }
        let details = groups.into_iter().map(|(name, folder, files)| {
            let head = match (names.len() > 1, folder) {
                (true, Some(there)) => format!("With {name}, {there}:\n"),
                (true, None) => format!("With {name}:\n"),
                (false, Some(there)) => format!("{}:\n", capital(there)),
                (false, None) => String::new(),
            };
            head + &listed(files)
        });
        let details = cut(&details.collect::<Vec<_>>().join("\n\n"), LONGEST_PLAN);
        let count = self.0.iter().map(|(.., files)| files.len()).sum();
        let question = format!("Share {} with {}?", many(count, "file"), hub_words::listed(&names));
        Ok(Some(Request { keys, question, details, ..Request::default() }))
    }
}

/// Asks before a conversation changes something where someone sees it who may not know all that it knows.
async fn before_changing(
    work: &Work,
    places: impl IntoIterator<Item = Spot>,
    details: String,
) -> Result<Option<Request>, Failure> {
    let mut all: Vec<Spot> = Vec::new();
    for place in places {
        if !all.contains(&place) {
            all.push(place);
        }
    }
    sharing(work, &all, |who| format!("Change photos or files that {who} can see?"), details).await
}

/// Those that exist. The others are told about when the job runs.
async fn those(work: &Work, viewer: &Viewer, ids: &[Uuid]) -> Vec<File> {
    let mut files = Vec::new();
    for id in ids {
        files.extend(work.account.hub.files.file(viewer, *id).await);
    }
    files
}

/// Does the same with each of them, and says for which it did not work.
async fn each<T, F: Future<Output = hub_files::Result<T>>>(
    ids: &[Uuid],
    change: impl Fn(Uuid) -> F,
) -> Result<(Vec<T>, String), Failure> {
    if ids.is_empty() {
        return Err(Failure("Say which ones, by their ids".into()));
    }
    let (mut done, mut failed) = (Vec::new(), String::new());
    for id in ids {
        match change(*id).await {
            Ok(changed) => done.push(changed),
            Err(error) => failed += &format!("\nNot {id}: {error}"),
        }
    }
    if done.is_empty() { Err(Failure(failed.trim_start().into())) } else { Ok((done, failed)) }
}

/// What is different about an album with these photos in it, or without them. Nothing if there are none.
async fn in_album(
    work: &Work,
    viewer: &Viewer,
    album: Uuid,
    photos: &[Uuid],
    are_new: bool,
) -> Result<Vec<ChangedThing>, Failure> {
    let files = &work.account.hub.files;
    let name = files.albums(viewer).await?.into_iter().find(|other| other.id == album).map(|album| album.name);
    let what = format!("{} {}", many(photos.len(), "photo"), if are_new { "added" } else { "removed" });
    let told = ChangedThing::new(How::Changed, "album", album, name.unwrap_or_default());
    Ok(if photos.is_empty() { vec![] } else { vec![told.with("Photos", None, Said::from(what))] })
}

fn needed<T>(value: Option<T>, name: &str) -> Result<T, Failure> {
    value.ok_or_else(|| Failure(format!("This needs {name}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum FileChange {
    /// Gives one file or folder a new name.
    Rename,
    /// Into another folder, or to where others see it, or fewer.
    Move,
    /// Puts a copy there.
    Copy,
    Trash,
    /// Out of the trash.
    BringBack,
    /// Makes an empty folder at a path. Moving something to a path makes the folders by itself.
    CreateFolder,
    /// One file is a newer version of an older one, or exactly the same once more. The older one in of gets its content,
    /// stays where it is, and keeps what it held before in its version history.
    NewVersion,
    /// Only says in about what a file is.
    Describe,
}

/// One change to some files.
#[derive(Deserialize, JsonSchema)]
pub struct FileStep {
    /// What to do.
    change: FileChange,
    /// Ids of files, photos or folders. A folder goes with everything in it.
    #[serde(default)]
    ids: Vec<Uuid>,
    /// The new name of one file or folder, also while it is moved or copied. A file keeps its ending, such as .pdf.
    #[serde(default)]
    name: Option<String>,
    /// Where to: the id of a folder.
    #[serde(default)]
    folder: Option<Uuid>,
    /// Where to: folders inside each other, such as House/Insurance, from `folder` on or from the top. Those that are
    /// missing are created.
    #[serde(default)]
    path: Option<String>,
    /// For new_version: the id of the older file.
    #[serde(default)]
    of: Option<Uuid>,
    /// Who sees it there. Left out, it stays with those who see it now. A new folder at the top needs it.
    #[serde(default)]
    place: Option<Place>,
    /// What one file is, in one sentence. People see it with the file and find the file by it. Works with every change.
    #[serde(default)]
    about: Option<String>,
}

impl FileStep {
    /// What it does with these, for people.
    fn in_words(&self, touched: &[File]) -> String {
        let to = [&self.path, &self.name].into_iter().flatten().filter(|_| !touched.is_empty());
        let to: String = to.map(|to| format!(" to {to}")).collect();
        format!("{}{to}\n{}\n\n", self.title(), in_a_row(touched))
    }

    /// Where it goes, for people, such as `in House/Insurance`.
    async fn goes_into(&self, work: &Work, viewer: &Viewer) -> Result<Option<String>, Failure> {
        if let Some(older) = self.older() {
            let older = work.account.hub.files.file(viewer, older).await?;
            return Ok(Some(format!("as a newer version of “{}”", older.name)));
        }
        let from = match self.folder {
            Some(folder) => Some(work.account.hub.files.file(viewer, folder).await?.name),
            None => None,
        };
        let path = self.path.clone().filter(|path| !path.is_empty());
        let steps: Vec<String> = from.into_iter().chain(path).collect();
        Ok((!steps.is_empty()).then(|| format!("in {}", steps.join("/"))))
    }

    fn has_destination(&self) -> bool {
        matches!(self.change, FileChange::Move | FileChange::Copy | FileChange::CreateFolder)
    }

    /// The file that gets a newer version.
    fn older(&self) -> Option<Uuid> {
        self.of.filter(|_| self.change == FileChange::NewVersion)
    }

    /// Who sees it where it goes. `None` if it stays with those who see it now.
    async fn spot(&self, work: &Work, viewer: &Viewer) -> Result<Option<Spot>, Failure> {
        if let (Some(older), [new]) = (self.older(), &self.ids[..]) {
            let files = &work.account.hub.files;
            // Nobody gets to see anything new if it holds the same.
            let is_same = files.are_the_same(viewer, *new, older).await?;
            return Ok(if is_same { None } else { Some(files.file(viewer, older).await?.space.into()) });
        }
        if !self.has_destination() {
            return Ok(None);
        }
        Ok(match (self.folder, &self.place) {
            (Some(folder), _) => Some(work.account.hub.files.file(viewer, folder).await?.space.into()),
            (None, Some(place)) => Some(space(work, place).await?),
            (None, None) => None,
        })
    }

    fn title(&self) -> String {
        let files = many(self.ids.len(), "file");
        let name = || shortened(self.path.as_deref().or(self.name.as_deref()).unwrap_or_default(), 60);
        match self.change {
            FileChange::Rename => "Renaming a file".into(),
            FileChange::Move => format!("Moving {files}"),
            FileChange::Copy => format!("Copying {files}"),
            FileChange::Trash => format!("Moving {files} to the trash"),
            FileChange::BringBack => format!("Restoring {files}"),
            FileChange::CreateFolder => format!("Creating the folder {}", name()),
            FileChange::NewVersion => "Updating a file to a newer version".into(),
            FileChange::Describe => "Adding a description to a file".into(),
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ChangeFilesInput {
    /// All changes that belong together, in their order, also if they are hundreds. Then people see them as one, and are
    /// asked once if they have to allow it.
    changes: Vec<FileStep>,
}

impl ChangeFilesInput {
    fn ids(&self) -> Vec<Uuid> {
        self.changes.iter().flat_map(|step| &step.ids).copied().collect()
    }
}

/// The folders that a job knows or makes on the way.
struct Tree {
    folders: Vec<FolderPlace>,
    made: Vec<File>,
}

impl Tree {
    async fn new(work: &Work, viewer: &Viewer) -> Result<Self, Failure> {
        Ok(Self { folders: work.account.hub.files.folders(viewer).await?, made: Vec::new() })
    }

    /// Such as "House/Insurance", for people.
    fn path(&self, folder: Option<Uuid>) -> String {
        let folder = folder.and_then(|id| self.folders.iter().find(|folder| folder.id == id));
        folder.map_or_else(|| "No folder".into(), |folder| path(&self.folders, folder))
    }

    /// The folder at the end of a path. Those that are missing are made.
    async fn walk(
        &mut self,
        work: &Work,
        viewer: &Viewer,
        from: Destination,
        path: &str,
    ) -> Result<Destination, Failure> {
        let mut at = from;
        for name in path.split('/').map(str::trim).filter(|name| !name.is_empty()) {
            let is_it = |folder: &&FolderPlace| {
                (folder.space, folder.parent) == (at.space, at.parent)
                    && folder.name.to_lowercase() == name.to_lowercase()
                    && (folder.home.is_none() || at.parent.is_some())
            };
            let known = self.folders.iter().find(is_it).map(|folder| folder.id);
            let id = match known {
                Some(id) => id,
                None => self.make(work, viewer, at, name).await?,
            };
            at.parent = Some(id);
        }
        Ok(at)
    }

    async fn make(&mut self, work: &Work, viewer: &Viewer, at: Destination, name: &str) -> Result<Uuid, Failure> {
        let new = NewFolder { space: at.space, parent: at.parent, name: name.into(), keep_out_of_photos: false };
        let folder = work.account.hub.files.create_folder(viewer, new).await?;
        let within = at.parent.map(|_| self.path(at.parent).into());
        self.folders.push(FolderPlace {
            id: folder.id,
            space: folder.space,
            parent: folder.parent,
            name: folder.name.clone(),
            home: folder.home.clone(),
        });
        let told = ChangedThing::new(How::Added, "folder", folder.id, &*folder.name).with("Folder", None, within);
        work.can_go_back(Back::RemoveFolder { id: folder.id }, vec![told]).await?;
        let id = folder.id;
        self.made.push(folder);
        Ok(id)
    }
}

/// What a job has done so far.
#[derive(Default)]
struct Tally {
    renamed: usize,
    moved: usize,
    /// They were in the right place before.
    there: usize,
    copied: usize,
    trashed: usize,
    updated: usize,
    restored: usize,
    described: usize,
    changed: Vec<File>,
    failed: Vec<String>,
}

impl Tally {
    fn in_words(&self, folders: usize) -> String {
        let counts = [
            (self.moved, "moved"),
            (self.there, "already there"),
            (self.renamed, "renamed"),
            (self.copied, "copied"),
            (self.trashed, "in the trash now"),
            (self.updated, "updated to a newer version"),
            (self.restored, "restored"),
            (self.described, "described"),
        ];
        let folders = (folders > 0).then(|| format!("{} created", many(folders, "folder")));
        let counts = counts.iter().filter(|(count, _)| *count > 0).map(|(count, what)| format!("{count} {what}"));
        counts.chain(folders).collect::<Vec<_>>().join(", ")
    }
}

/// What happened to a file, for people.
pub(super) fn told(how: How, file: &File) -> ChangedThing {
    let kind = match file.kind {
        FileKind::Photo => "photo",
        FileKind::Video => "video",
        FileKind::Folder => "folder",
        _ => "file",
    };
    ChangedThing::new(how, kind, file.id, &*file.name)
}

/// What changes about one file, and how it goes back.
struct Files<'a> {
    work: &'a Work,
    viewer: &'a Viewer,
    names: &'a Names,
    tree: Tree,
    tally: Tally,
}

impl Files<'_> {
    async fn rename(&mut self, file: File, name: &str) -> Result<File, Failure> {
        let files = &self.work.account.hub.files;
        let name = if file.kind == FileKind::Folder { name.to_owned() } else { renamed(&file.name, name.trim()) };
        let change = ChangeFile { name: Some(name), ..ChangeFile::default() };
        let renamed = files.change(self.viewer, file.id, change).await?;
        let told = told(How::Changed, &renamed).with("Name", Said::from(&*file.name), Said::from(&*renamed.name));
        let back = Back::RenameFile { id: file.id, name: file.name, now: Some(renamed.name.clone()) };
        self.work.can_go_back(back, vec![told]).await?;
        self.tally.renamed += 1;
        Ok(renamed)
    }

    async fn describe(&mut self, file: File, about: &str) -> Result<File, Failure> {
        let change = ChangeFile { about: Some(about.into()), ..ChangeFile::default() };
        let described = self.work.account.hub.files.change(self.viewer, file.id, change).await?;
        let before = (!file.about.is_empty()).then(|| Said::from(&*file.about));
        let told = told(How::Changed, &described).with("Description", before, Said::from(&*described.about));
        let back = Back::DescribeFile { id: file.id, about: file.about, now: described.about.clone() };
        self.work.can_go_back(back, vec![told]).await?;
        self.tally.described += 1;
        Ok(described)
    }

    /// Where a step takes this file.
    async fn destination(
        &mut self,
        step: &FileStep,
        spot: Option<Audience>,
        file: &File,
    ) -> Result<Destination, Failure> {
        let from = Destination { space: spot.unwrap_or(file.space), parent: step.folder };
        self.tree.walk(self.work, self.viewer, from, step.path.as_deref().unwrap_or_default()).await
    }

    async fn change(&mut self, step: &FileStep, spot: Option<Audience>, id: Uuid) -> Result<File, Failure> {
        let (work, viewer) = (self.work, self.viewer);
        let files = &work.account.hub.files;
        let file = files.file(viewer, id).await?;
        Ok(match step.change {
            FileChange::Rename => self.rename(file, needed(step.name.as_deref(), "a name")?).await?,
            FileChange::Move => {
                let to = self.destination(step, spot, &file).await?;
                let was = Destination { space: file.space, parent: file.parent };
                let folder = |place: Destination| Said::from(self.tree.path(place.parent));
                let who = |place: Destination| Said::from(capital(&self.names.who(place.space)));
                let told = told(How::Changed, &file).with("Folder", folder(was), folder(to)).with(
                    "Visible to",
                    who(was),
                    who(to),
                );
                let mut moved = if was == to {
                    self.tally.there += 1;
                    file
                } else {
                    work.can_go_back(Back::MoveFile { id, to: was, now: Some(to) }, vec![told]).await?;
                    self.tally.moved += 1;
                    let change = ChangeFile { move_to: Some(to), whole: true, ..ChangeFile::default() };
                    files.change(viewer, id, change).await?
                };
                if let Some(name) = step.name.as_deref().filter(|name| *name != moved.name) {
                    moved = self.rename(moved, name).await?;
                }
                moved
            }
            FileChange::Copy => {
                let to = self.destination(step, spot, &file).await?;
                let mut copy = files.copy_beside(viewer, id, to).await?;
                let told = told(How::Added, &copy).with("Folder", None, Said::from(self.tree.path(to.parent)));
                work.can_go_back(Back::ToTrash { id: copy.id }, vec![told]).await?;
                if let Some(name) = step.name.as_deref().filter(|name| *name != copy.name) {
                    copy = self.rename(copy, name).await?;
                }
                self.tally.copied += 1;
                copy
            }
            FileChange::Trash => {
                files.move_to_trash_as_part(viewer, id).await?;
                work.can_go_back(Back::FromTrash { id }, vec![told(How::Deleted, &file)]).await?;
                self.tally.trashed += 1;
                file
            }
            FileChange::BringBack => {
                let back = files.bring_back(viewer, id).await?;
                work.can_go_back(Back::ToTrash { id }, vec![told(How::Added, &back)]).await?;
                self.tally.restored += 1;
                back
            }
            FileChange::NewVersion => {
                let older = files.file(viewer, needed(step.of, "of, the id of the older file")?).await?;
                let to = Destination { space: older.space, parent: older.parent };
                let was = Destination { space: file.space, parent: file.parent };
                if spot.is_some() && was.space != to.space {
                    // The older one can only take over what those who see it may see.
                    work.can_go_back(Back::MoveFile { id, to: was, now: Some(to) }, vec![]).await?;
                    let change = ChangeFile { move_to: Some(to), whole: true, ..ChangeFile::default() };
                    files.change(viewer, id, change).await?;
                }
                let (updated, version) = files.become_version(viewer, id, older.id).await?;
                let (new, old) = (Named::file(id), Named::file(older.id));
                work.account.hub.linked.attachments.became(&key(&new), &key(&old)).await?;
                let told = told(How::Changed, &updated).with(
                    "Content",
                    Said::from(size(older.size as i64)),
                    Said::from(size(updated.size as i64)),
                );
                work.can_go_back(Back::PartFiles { new: id, old: older.id, version }, vec![told]).await?;
                self.tally.updated += 1;
                updated
            }
            FileChange::CreateFolder => file,
            FileChange::Describe => {
                needed(step.about.as_ref(), "about")?;
                file
            }
        })
    }

    async fn step(&mut self, step: &FileStep) -> Result<(), Failure> {
        let work = self.work;
        let spot = match step.spot(work, self.viewer).await? {
            Some(spot) => Some(spot.made(&work.account).await?),
            None => None,
        };
        if step.change == FileChange::CreateFolder {
            let from = Destination { space: needed(spot, "a place or a folder")?, parent: step.folder };
            let path = needed(step.path.as_deref().or(step.name.as_deref()), "a path")?;
            let before = self.tree.made.len();
            let there = self.tree.walk(work, self.viewer, from, path).await?;
            if self.tree.made.len() == before {
                let there = there.parent.map(|id| id.to_string()).unwrap_or_default();
                return Err(Failure(format!("There is a folder {path} already, with the id {there}")));
            }
            return Ok(());
        }
        if step.ids.is_empty() {
            return Err(Failure("Say which ones, by their ids".into()));
        }
        if (step.name.is_some() || step.about.is_some()) && step.ids.len() > 1 {
            return Err(Failure("Give name and about to one file at a time".into()));
        }
        for id in &step.ids {
            let mut changed = self.change(step, spot, *id).await;
            if let Ok(file) = &changed
                && let Some(about) = step.about.as_deref().filter(|about| *about != file.about)
            {
                changed = self.describe(file.clone(), about).await;
            }
            match changed {
                Ok(file) => self.tally.changed.push(file),
                Err(Failure(why)) => self.tally.failed.push(format!("{id}: {why}")),
            }
        }
        Ok(())
    }
}

/// Whether this leaves alone what was there before the conversation began, so that nothing of theirs gets a place where
/// they do not look for it.
pub async fn changes_only_what_is_new(work: &Work, input: &serde_json::Value) -> Result<bool, Failure> {
    let input = ChangeFilesInput::deserialize(input)?;
    let leaves_them = |step: &&FileStep| matches!(step.change, FileChange::Copy | FileChange::CreateFolder);
    let ids: Vec<Uuid> =
        input.changes.iter().filter(|step| !leaves_them(step)).flat_map(|step| &step.ids).copied().collect();
    let touched = those(work, &viewer(work).await?, &ids).await;
    // What somebody uploaded to have it put away is as new, however long that is ago.
    let theirs = put_away::of(&work.account, work.talk.shown.id).await?;
    let is_new = |file: &File| file.added_at >= work.talk.shown.created_at || theirs.contains(&file.id);
    Ok(touched.len() == ids.len() && touched.iter().all(is_new))
}

/// What happens to which files, for people.
pub async fn file_changes_in_words(work: &Work, input: &serde_json::Value) -> Result<String, Failure> {
    let input = ChangeFilesInput::deserialize(input)?;
    let viewer = viewer(work).await?;
    let mut words = String::new();
    for step in &input.changes {
        words += &step.in_words(&those(work, &viewer, &step.ids).await);
    }
    Ok(cut(words.trim_end(), LONGEST_PLAN))
}

pub struct ChangeFiles;

impl Job for ChangeFiles {
    type Input = ChangeFilesInput;
    const NAME: &'static str = "change_files";
    const CHANGES: bool = true;
    const ABOUT: &'static str = "Renames, moves, copies and trashes photos, files and folders of the home hub, restores them from the trash, and creates folders, for one file or for all of them at once. \
        To put many files in order, look at all of them first (open files/all) and into those whose name says too little. \
        Then make few folders with names that everyone at home understands, keep the ones people made themselves, and do everything \
        in one call. Moving to home shares something with everyone at home, and moving to some people or to private takes it away \
        from the others. Only people can delete for good. If someone asked for it, do it and say in a few words what is where \
        now: they can undo all of it at once. If you think of it yourself and it is about many files, ask first.";
    const UNASKED: Option<Area> = Some(Area::Files);

    fn cannot_undo(work: &Work, input: &Self::Input) -> Option<String> {
        let replaces =
            |step: &FileStep| matches!(step.change, FileChange::Rename | FileChange::Move | FileChange::Trash);
        let replaces = input.changes.iter().any(replaces);
        (replaces && !work.may_replace(Area::Files)).then(|| "People keep these files where they want them".into())
    }

    fn title(input: &Self::Input) -> String {
        match &input.changes[..] {
            [step] => step.title(),
            steps if steps.iter().all(|step| step.change == FileChange::CreateFolder) => {
                format!("Creating {}", many(steps.len(), "folder"))
            }
            _ => {
                let mut ids = input.ids();
                ids.sort_unstable();
                ids.dedup();
                format!("Organizing {}", many(ids.len(), "file"))
            }
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let viewer = viewer(work).await?;
        let (mut places, mut spots, mut details) = (Vec::new(), Vec::new(), String::new());
        let (mut is_private, mut shared) = (work.is_private(), Shared::default());
        for step in &input.changes {
            let touched = those(work, &viewer, &step.ids).await;
            let to = step.spot(work, &viewer).await?;
            is_private |= !secrecy(&touched).is_open();
            details += &step.in_words(&touched);
            if let Some(to) = &to {
                shared.add(work, &touched, to, step.goes_into(work, &viewer).await?);
            }
            // A copy leaves the file as it is.
            if step.change != FileChange::Copy {
                places.extend(&step.ids);
                spots.extend(touched.iter().map(|file| Spot::from(file.space)));
            }
            places.extend(step.folder.into_iter().chain(step.older()));
            spots.extend(to);
        }
        if let Some(request) = shared.before(work).await? {
            return Ok(Some(request));
        }
        let details = cut(details.trim_end(), LONGEST_PLAN);
        let reach = work.account.hub.files.reach(&places).await?;
        if let Some(request) = reaching_homes(is_private, &reach.owners, &reach.seen_by, details.clone()) {
            return Ok(Some(request));
        }
        before_changing(work, spots, details).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        // Before anybody looks, because they see a group only once it is there.
        for step in &input.changes {
            if let Some(place) = &step.place {
                space(work, place).await?.made(&work.account).await?;
            }
        }
        let viewer = &viewer(work).await?;
        let zone = zone(work).await?;
        let names = &work.account.groups.names().await?;
        let tree = Tree::new(work, viewer).await?;
        let mut files = Files { work, viewer, names, tree, tally: Tally::default() };
        for (at, step) in input.changes.iter().enumerate() {
            if let Err(Failure(why)) = files.step(step).await {
                files.tally.failed.push(format!("change {}: {why}", at + 1));
            }
        }
        let Files { tree, tally, .. } = files;
        let failed: String = tally.failed.iter().take(MOST_LISTED).map(|line| format!("\nNot {line}")).collect();
        let more = tally.failed.len().saturating_sub(MOST_LISTED);
        let failed = if more > 0 { format!("{failed}\nand {more} more") } else { failed };
        if tally.changed.is_empty() && tree.made.is_empty() {
            return Err(Failure(failed.trim_start().into()));
        }
        recorder::about(tally.changed.iter().chain(&tree.made).map(|file| &*file.name));
        let mut text = format!("Done: {}.\n{}", tally.in_words(tree.made.len()), lines(&tree.made, names, &zone));
        if tally.changed.len() <= MOST_LISTED {
            text += &lines(&tally.changed, names, &zone);
        }
        text += &format!(
            "The person can undo it. You can do that for them with changes.undo and the id {}.",
            work.doer.deed
        );
        let seen: Vec<File> = tally.changed.into_iter().chain(tree.made).collect();
        Ok(Output::new(text + &failed, secrecy(&seen)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Arrangement {
    /// A new album with a name in a place, with these photos if there are any.
    CreateAlbum,
    AddToAlbum,
    /// The photos themselves stay.
    RemoveFromAlbum,
    RenameAlbum,
    /// Has one photo of the album stand for it.
    SetCover,
    /// The photos themselves stay.
    DeleteAlbum,
    /// Says that someone is in the photos. Whoever is private stays that way: only those who can see them see it.
    TagPerson,
    /// Says that a person is not in the photos.
    UntagPerson,
    /// They are screenshots. Those are kept apart from the photos.
    IsScreenshot,
    /// They are pictures of papers, such as receipts. Those are kept apart from the photos.
    IsPaper,
    /// They are real photos, neither screenshots nor papers.
    IsPhoto,
    /// Says when they were taken, for scanned photos and cameras with a wrong clock. taken_at is for the earliest of
    /// them, and the others move along, so that the time between them stays.
    TakenAt,
    /// Says where they were taken.
    TakenIn,
    /// Shows this one of nearly equal photos, in front of the others.
    IsBest,
    /// Shows it on its own again, apart from nearly equal ones.
    ShowAlone,
    /// Takes back something the hub did by itself, see the place photos/organized.
    Undo,
    /// Does it again after it was taken back.
    Redo,
}

#[derive(Deserialize, JsonSchema)]
pub struct ArrangePhotosInput {
    /// What to do.
    change: Arrangement,
    /// Ids of photos or videos. Give all at once if the same happens to them.
    #[serde(default)]
    photos: Vec<Uuid>,
    /// The id of the album.
    #[serde(default)]
    album: Option<Uuid>,
    /// The name of the album.
    #[serde(default)]
    name: Option<String>,
    /// Who sees a new album. An album of the home only holds photos of the home.
    #[serde(default)]
    place: Option<Place>,
    /// The id of the person, from people.list or contacts.find.
    #[serde(default)]
    person: Option<Uuid>,
    /// When the earliest of them was taken, as local time, such as 1994-07-12T15:00:00.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    taken_at: Option<DateTime>,
    /// The town where they were taken, with its region or country, such as "Rome, Italy". Empty if nobody knows.
    #[serde(default)]
    town: Option<String>,
    /// The id of what the hub did.
    #[serde(default)]
    done: Option<Uuid>,
}

pub struct ArrangePhotos;

impl Job for ArrangePhotos {
    type Input = ArrangePhotosInput;
    const NAME: &'static str = "arrange_photos";
    const CHANGES: bool = true;
    const ABOUT: &'static str = "Organizes photos: makes and changes albums, says who is in photos and when and where they were taken, sorts \
        screenshots and pictures of papers out, chooses the best of nearly equal photos, and undoes what the hub did \
        automatically. The hub learns from it. Look at the photos you found with open before you put \
        them into an album, and leave out what does not belong there. Nothing is deleted, so do it and say \
        what you did instead of asking first. Only tag people if someone told you who it is.";
    const UNASKED: Option<Area> = Some(Area::Files);

    fn cannot_undo(work: &Work, input: &Self::Input) -> Option<String> {
        use Arrangement::{AddToAlbum, CreateAlbum, RemoveFromAlbum, RenameAlbum};
        let can = matches!(input.change, CreateAlbum | AddToAlbum | RemoveFromAlbum | RenameAlbum);
        if !can {
            return Some("Of all this, only albums can be undone".into());
        }
        let replaces = matches!(input.change, RemoveFromAlbum | RenameAlbum) && !work.may_replace(Area::Files);
        replaces.then(|| "People made this album as they like it".into())
    }

    fn title(input: &Self::Input) -> String {
        let photos = many(input.photos.len(), "photo");
        let name = shortened(input.name.as_deref().unwrap_or("an album"), 60);
        match input.change {
            Arrangement::CreateAlbum => format!("Creating the album {name}"),
            Arrangement::AddToAlbum => format!("Adding {photos} to an album"),
            Arrangement::RemoveFromAlbum => format!("Removing {photos} from an album"),
            Arrangement::RenameAlbum => format!("Renaming an album to {name}"),
            Arrangement::SetCover => "Setting the cover of an album".into(),
            Arrangement::DeleteAlbum => "Deleting an album, but not its photos".into(),
            Arrangement::TagPerson | Arrangement::UntagPerson => format!("Tagging people in {photos}"),
            Arrangement::TakenAt => format!("Setting the date of {photos}"),
            Arrangement::TakenIn => {
                let town = shortened(input.town.as_deref().unwrap_or("a town"), 60);
                format!("Setting the location of {photos} to {town}")
            }
            Arrangement::Undo | Arrangement::Redo => "Changing how photos are organized".into(),
            _ => format!("Organizing {photos}"),
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let viewer = viewer(work).await?;
        let files = &work.account.hub.files;
        // Nothing private gets into an album of the home, so nothing is shared here but names.
        let touched = those(work, &viewer, &input.photos).await;
        let places: Vec<Uuid> = input.photos.iter().copied().chain(input.album).collect();
        let reach = files.reach(&places).await?;
        let details = format!("{}\n{}", Self::title(input), listed(&touched));
        let is_private = work.is_private() || !secrecy(&touched).is_open();
        if let Some(request) = reaching_homes(is_private, &reach.owners, &reach.seen_by, details) {
            return Ok(Some(request));
        }
        let mut places: Vec<Spot> = touched.iter().map(|file| file.space.into()).collect();
        if let Some(place) = input.place.as_ref().filter(|_| input.change == Arrangement::CreateAlbum) {
            places.push(space(work, place).await?);
        }
        if let Some(album) = input.album {
            let albums = files.albums(&viewer).await?.into_iter();
            places.extend(albums.filter(|other| other.id == album).map(|album| album.space.into()));
        }
        if let Some(done) = input.done {
            let deeds = files.deeds(&viewer).await?.into_iter();
            places.extend(deeds.filter(|deed| deed.id == done).map(|deed| deed.space.into()));
        }
        before_changing(work, places, Self::title(input)).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let new_in = match &input.place {
            Some(place) if input.change == Arrangement::CreateAlbum => {
                Some(space(work, place).await?.made(&work.account).await?)
            }
            _ => None,
        };
        let viewer = &viewer(work).await?;
        let files = &work.account.hub.files;
        let photos = &input.photos;
        let done =
            |count: usize, failed: String, hint: &str| format!("Done with {}. {hint}{failed}", many(count, "photo"));
        let text = match input.change {
            Arrangement::CreateAlbum => {
                let space = needed(new_in, "a place")?;
                let name = needed(input.name, "a name")?;
                let album = files.create_album(viewer, NewAlbum { space, name }).await?;
                let told = ChangedThing::new(How::Added, "album", album.id, &*album.name);
                work.can_go_back(Back::RemoveAlbum { id: album.id }, vec![told]).await?;
                let whose = work.account.groups.names().await?.of(space);
                let made = format!("Made the album “{}” in {whose}, id {}.", album.name, album.id);
                if photos.is_empty() {
                    return Ok(Output::new(made, space));
                }
                match each(photos, |id| files.add_to_album(viewer, album.id, id)).await {
                    Ok((added, failed)) => format!("{made} It has {}.{failed}", many(added.len(), "photo")),
                    Err(Failure(failed)) => format!("{made} It is empty, because no photo could be added.\n{failed}"),
                }
            }
            Arrangement::AddToAlbum => {
                let album = needed(input.album, "an album")?;
                let before = files.those_in_album(viewer, album, &photos).await?;
                let new: Vec<Uuid> = photos.iter().filter(|photo| !before.contains(photo)).copied().collect();
                let told = in_album(work, viewer, album, &new, true).await?;
                work.can_go_back(Back::RemoveFromAlbum { album, photos: new }, told).await?;
                let (added, failed) = each(photos, |id| files.add_to_album(viewer, album, id)).await?;
                done(added.len(), failed, "remove_from_album takes them out again.")
            }
            Arrangement::RemoveFromAlbum => {
                let album = needed(input.album, "an album")?;
                let before = files.those_in_album(viewer, album, &photos).await?;
                let told = in_album(work, viewer, album, &before, false).await?;
                work.can_go_back(Back::AddToAlbum { album, photos: before }, told).await?;
                let (gone, failed) = each(photos, |id| files.remove_from_album(viewer, album, id)).await?;
                done(gone.len(), failed, "add_to_album puts them in again.")
            }
            Arrangement::RenameAlbum => {
                let album = needed(input.album, "an album")?;
                let name = needed(input.name, "a name")?;
                let before = files.albums(viewer).await?.into_iter().find(|other| other.id == album);
                if let Some(before) = &before {
                    let told = ChangedThing::new(How::Changed, "album", album, name.trim()).with(
                        "Name",
                        Said::from(&*before.name),
                        Said::from(name.trim()),
                    );
                    work.can_go_back(Back::RenameAlbum { id: album, name: before.name.clone() }, vec![told]).await?;
                }
                files.rename_album(viewer, album, &name).await?;
                format!("Done. It was called “{}”.", before.map(|album| album.name).unwrap_or_default())
            }
            Arrangement::SetCover => {
                let album = needed(input.album, "an album")?;
                let cover = needed(photos.first().copied(), "a photo of the album")?;
                let before = files.albums(viewer).await?.into_iter().find(|other| other.id == album);
                files.choose_cover(viewer, album, cover).await?;
                let was = before.as_ref().and_then(|album| album.cover);
                if let Some((before, was)) = before.zip(was) {
                    let mut told = ChangedThing::new(How::Changed, "album", album, before.name);
                    told.fields.push(Field { name: "Cover".into(), was: None, became: None });
                    work.can_go_back(Back::AlbumCover { album, cover: was }, vec![told]).await?;
                }
                let before = was.map(|cover| format!(" Before, it was {cover}."));
                format!("The album has a new cover.{}", before.unwrap_or_default())
            }
            Arrangement::DeleteAlbum => {
                let album = needed(input.album, "an album")?;
                files.delete_album(viewer, album).await?;
                // The trash tells people about it.
                work.can_go_back(Back::RestoreAlbum { id: album }, vec![]).await?;
                "The album is deleted. All of its photos are still there, and the album can be restored in Activity for \
                 30 days."
                    .into()
            }
            Arrangement::TagPerson => {
                let person = needed(input.person, "a person")?;
                let who = files.whom(viewer, person).await?;
                let (tags, failed) = each(photos, |id| files.add_tag(viewer, id, NewTag::of(who))).await?;
                done(tags.len(), failed, "untag_person undoes it.")
            }
            Arrangement::UntagPerson => {
                let person = needed(input.person, "a person")?;
                let untag = |id| async move {
                    for tag in files.tags(viewer, id).await? {
                        if [Tagged::Person(person), Tagged::Contact(person)].contains(&tag.tag.who) {
                            files.remove_tag(viewer, id, tag.id).await?;
                        }
                    }
                    Ok(())
                };
                let (tags, failed) = each(photos, untag).await?;
                done(tags.len(), failed, "tag_person undoes it.")
            }
            Arrangement::IsScreenshot | Arrangement::IsPaper | Arrangement::IsPhoto => {
                let sort = match input.change {
                    Arrangement::IsScreenshot => Some(PhotoSort::Screenshot),
                    Arrangement::IsPaper => Some(PhotoSort::Paper),
                    _ => None,
                };
                let (sorted, failed) = each(photos, |id| files.sort_by_hand(viewer, id, sort)).await?;
                done(sorted.len(), failed, "The hub will treat photos that look like them the same way.")
            }
            Arrangement::TakenAt => {
                let zone = zone(work).await?;
                let first = needed(input.taken_at, "when, as taken_at")?;
                let first = zone.to_timestamp(first).map_err(|error| Failure(error.to_string()))?;
                let found = those(work, viewer, photos).await;
                let times: Vec<_> = found.iter().map(|file| (file.id, file.taken_at)).collect();
                let Some(before) = times.iter().map(|(_, at)| *at).min() else {
                    return Err(Failure("None of these photos exist".into()));
                };
                files.set_facts(viewer, PhotoFacts::moved(&times, first)).await?;
                let before = zone.to_datetime(before).strftime("%Y-%m-%dT%H:%M:%S");
                done(times.len(), String::new(), &format!("To undo it, give the same photos taken_at {before}."))
            }
            Arrangement::TakenIn => {
                let town = needed(input.town, "a town")?;
                let there = files.find_towns(viewer, &town, None).await?.into_iter().next();
                if there.is_none() && !town.trim().is_empty() {
                    return Err(Failure(format!("There is no town called {town}. Try a larger one close by.")));
                }
                let mut before: Vec<String> =
                    those(work, viewer, photos).await.into_iter().map(|file| file.location).collect();
                before.sort();
                before.dedup();
                let at = there.as_ref().map(|town| (town.latitude, town.longitude));
                files.set_facts(viewer, PhotoFacts::taken_in(photos.iter().copied(), at)).await?;
                let now = there.map_or("Nobody knows where they were taken.".into(), |town| {
                    format!("They were taken in {}.", town.address)
                });
                done(photos.len(), String::new(), &format!("{now} Before, it said: {before:?}."))
            }
            Arrangement::IsBest => {
                let (best, failed) = each(photos, |id| files.choose_best(viewer, id)).await?;
                done(best.len(), failed, "The others are behind it.")
            }
            Arrangement::ShowAlone => {
                let (alone, failed) = each(photos, |id| files.stand_alone(viewer, id)).await?;
                done(alone.len(), failed, "They are shown on their own.")
            }
            Arrangement::Undo | Arrangement::Redo => {
                let undo = input.change == Arrangement::Undo;
                files.undo_deed(viewer, needed(input.done, "the id of what the hub did, as done")?, undo).await?;
                if undo { "Undone. redo does it again.".into() } else { "Done again.".into() }
            }
        };
        Ok(text.into())
    }
}
