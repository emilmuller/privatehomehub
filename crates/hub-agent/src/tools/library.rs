//! Photos and files: looking through them, putting them in order and taking that back. The search finds them. Nothing here is lost for good, because
//! only people empty the trash.

use std::collections::HashMap;

use hub_files::Viewer;
use hub_protocol::{
    Audience, ChangeFile, DeedKind, Destination, File, FolderPlace, NewAlbum, NewFolder, NewTag, PhotoFacts, PhotoSort,
    Tagged, ai::Area,
};
use jiff::{civil::DateTime, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Place, Request, Spot, Work, first_words,
    open::{Asked, Opened},
    reaching_homes,
    reading::{about, viewer},
    sharing,
};
use crate::{account::WorksFor, clock, groups::Names, recorder, secrecy::Secrecy, unasked::Back};

const MOST: usize = 200;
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
    let zone = zone(work).await?;
    let files = &work.account.hub.files;
    let names = &work.account.groups.names().await?;
    let whose = |space: Audience| names.of(space);
    let before = seen_before(asked)?;
    let mut lines: Vec<(Audience, String)> = Vec::new();
    match part {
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

/// Their names, one per line, for whoever has to say yes.
fn listed<'a>(files: impl IntoIterator<Item = &'a File>) -> String {
    let names: Vec<&str> = files.into_iter().map(|file| &*file.name).collect();
    let more = if names.len() > 20 { format!("\nand {} more", names.len() - 20) } else { String::new() };
    names[..names.len().min(20)].join("\n") + &more
}

/// Such as "House/Insurance".
fn path(folders: &[FolderPlace], folder: &FolderPlace) -> String {
    let by_id: HashMap<Uuid, &FolderPlace> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let above = |folder: &&FolderPlace| folder.parent.and_then(|id| by_id.get(&id).copied());
    let mut names: Vec<&str> = std::iter::successors(Some(folder), above).map(|folder| &*folder.name).collect();
    names.reverse();
    names.join("/")
}

/// Asks before files get to someone who does not see them yet.
async fn before_sharing(work: &Work, files: &[File], to: &Spot) -> Result<Option<Request>, Failure> {
    let account = &work.account;
    let news: Vec<&File> = files.iter().filter(|file| !to.may_know(account, &file.space.into())).collect();
    if news.is_empty() {
        return Ok(None);
    }
    Ok(Some(Request {
        keys: vec![format!("files:{}", to.key(account))],
        question: format!("Share {} with {}?", many(news.len(), "file"), to.who(account).await?),
        details: listed(news),
        can_always: false,
        always: None,
    }))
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
    /// Makes a new folder with a name.
    CreateFolder,
}

#[derive(Deserialize, JsonSchema)]
pub struct ChangeFilesInput {
    /// What to do.
    change: FileChange,
    /// Ids of files, photos or folders. Give all at once if the same happens to them.
    #[serde(default)]
    ids: Vec<Uuid>,
    /// The new name. A file keeps its ending, such as .pdf.
    #[serde(default)]
    name: Option<String>,
    /// The id of the folder to move or copy into, or to create the new one in.
    #[serde(default)]
    folder: Option<Uuid>,
    /// Instead of a folder: the top of the files that these people see.
    #[serde(default)]
    place: Option<Place>,
}

impl ChangeFilesInput {
    /// `None` if this change has none.
    async fn destination(&self, work: &Work) -> Result<Option<Spot>, Failure> {
        if !self.has_destination() {
            return Ok(None);
        }
        Ok(Some(match self.folder {
            Some(folder) => work.account.hub.files.file(&viewer(work).await?, folder).await?.space.into(),
            None => space(work, needed(self.place.as_ref(), "a folder or a place")?).await?,
        }))
    }

    fn has_destination(&self) -> bool {
        matches!(self.change, FileChange::Move | FileChange::Copy | FileChange::CreateFolder)
    }
}

pub struct ChangeFiles;

impl Job for ChangeFiles {
    type Input = ChangeFilesInput;
    const NAME: &'static str = "change_files";
    const CHANGES: bool = true;
    const ABOUT: &'static str = "Renames, moves, copies and trashes photos, files and folders of the home hub, restores them from the trash, and creates folders. Moving to home shares something with everyone at home, and moving to \
        some people or to private takes it away from the others. Only people can delete for good. If someone asked for it, do it and \
        say how to undo it. If you think of it yourself and it is about many files, ask first.";
    const UNASKED: Option<Area> = Some(Area::Files);

    fn cannot_undo(work: &Work, input: &Self::Input) -> Option<String> {
        let replaces = matches!(input.change, FileChange::Rename | FileChange::Move | FileChange::Trash);
        (replaces && !work.may_replace()).then(|| "People keep these files where they want them".into())
    }

    fn title(input: &Self::Input) -> String {
        let files = many(input.ids.len(), "file");
        match input.change {
            FileChange::Rename => "Renaming a file".into(),
            FileChange::Move => format!("Moving {files}"),
            FileChange::Copy => format!("Copying {files}"),
            FileChange::Trash => format!("Moving {files} to the trash"),
            FileChange::BringBack => format!("Restoring {files}"),
            FileChange::CreateFolder => {
                format!("Creating the folder {}", first_words(input.name.as_deref().unwrap_or_default(), 60))
            }
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let viewer = viewer(work).await?;
        let touched = those(work, &viewer, &input.ids).await;
        let to = input.destination(work).await?;
        let mut what = Self::title(input);
        if let Some(name) = &input.name {
            what += &format!(": {name}");
        }
        // A copy leaves the file as it is.
        let changed = if input.change == FileChange::Copy { &[][..] } else { &input.ids[..] };
        let places: Vec<Uuid> = changed.iter().copied().chain(input.folder).collect();
        let reach = work.account.hub.files.reach(&places).await?;
        let details = format!("{what}\n{}", listed(&touched));
        let is_private = work.is_private() || !secrecy(&touched).is_open();
        if let Some(request) = reaching_homes(is_private, &reach.owners, &reach.seen_by, details.clone()) {
            return Ok(Some(request));
        }
        if let Some(to) = &to
            && let Some(request) = before_sharing(work, &touched, to).await?
        {
            return Ok(Some(request));
        }
        let changed = touched.iter().filter(|file| changed.contains(&file.id)).map(|file| file.space.into());
        before_changing(work, changed.chain(to), details).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        // Before anybody looks, because they see a group only once it is there.
        let to = match input.destination(work).await? {
            Some(spot) => Some(Destination { space: spot.made(&work.account).await?, parent: input.folder }),
            None => None,
        };
        let to = || to.ok_or_else(|| Failure("This needs a place".into()));
        let viewer = &viewer(work).await?;
        let zone = zone(work).await?;
        let names = &work.account.groups.names().await?;
        let files = &work.account.hub.files;
        let ids = &input.ids;
        let (changed, failed, hint) = match input.change {
            FileChange::Rename => {
                let [id] = ids[..] else { return Err(Failure("Rename one at a time".into())) };
                let before = files.file(viewer, id).await?.name;
                work.can_go_back(Back::RenameFile { id, name: before.clone() }).await?;
                let change = ChangeFile { name: Some(needed(input.name, "a name")?), ..Default::default() };
                let file = files.change(viewer, id, change).await?;
                (vec![file], String::new(), format!("It was called “{before}”."))
            }
            FileChange::Move => {
                let to = to()?;
                // Where each was, so that it can go back there.
                let mut before = String::new();
                for file in those(work, viewer, ids).await {
                    let folder = file.parent.map_or("at the top".into(), |folder| format!("in folder {folder}"));
                    before += &format!("\n{} was {folder} of {}", file.id, names.of(file.space));
                    let to = Destination { space: file.space, parent: file.parent };
                    work.can_go_back(Back::MoveFile { id: file.id, to }).await?;
                }
                let change = || ChangeFile { move_to: Some(to), whole: true, ..Default::default() };
                let (moved, failed) = each(ids, |id| files.change(viewer, id, change())).await?;
                (moved, failed, format!("To undo it, move them back to where they were:{before}"))
            }
            FileChange::Copy => {
                let to = to()?;
                let (copies, failed) = each(ids, |id| files.copy_beside(viewer, id, to)).await?;
                for copy in &copies {
                    work.can_go_back(Back::ToTrash { id: copy.id }).await?;
                }
                (copies, failed, "These are the copies.".into())
            }
            FileChange::Trash => {
                let gone = |id| async move {
                    files.move_to_trash(viewer, id, None, true).await?;
                    files.file(viewer, id).await
                };
                let (gone, failed) = each(ids, gone).await?;
                for file in &gone {
                    work.can_go_back(Back::FromTrash { id: file.id }).await?;
                }
                (gone, failed, "They are in the trash. bring_back restores them.".into())
            }
            FileChange::BringBack => {
                let (back, failed) = each(ids, |id| files.bring_back(viewer, id)).await?;
                for file in &back {
                    work.can_go_back(Back::ToTrash { id: file.id }).await?;
                }
                (back, failed, "They are restored.".into())
            }
            FileChange::CreateFolder => {
                let Destination { space, parent } = to()?;
                let name = needed(input.name, "a name")?;
                let folder = files.create_folder(viewer, NewFolder { space, parent, name, keep_out_of_photos: false });
                let folder = folder.await?;
                work.can_go_back(Back::ToTrash { id: folder.id }).await?;
                (vec![folder], String::new(), "The folder is empty.".into())
            }
        };
        if input.change != FileChange::CreateFolder {
            recorder::about(changed.iter().map(|file| &*file.name));
        }
        let text = format!("Done with {}:\n{}{hint}{failed}", changed.len(), lines(&changed, names, &zone));
        Ok(Output::new(text, secrecy(&changed)))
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
    /// Says that a person or a contact is in the photos. Only those who can see the contact see that.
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
    /// The id of the person or the contact.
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
        let replaces = matches!(input.change, RemoveFromAlbum | RenameAlbum) && !work.may_replace();
        replaces.then(|| "People made this album as they like it".into())
    }

    fn title(input: &Self::Input) -> String {
        let photos = many(input.photos.len(), "photo");
        let name = first_words(input.name.as_deref().unwrap_or("an album"), 60);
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
                let town = first_words(input.town.as_deref().unwrap_or("a town"), 60);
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
                work.can_go_back(Back::RemoveAlbum { id: album.id }).await?;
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
                let new = photos.iter().filter(|photo| !before.contains(photo)).copied().collect();
                work.can_go_back(Back::RemoveFromAlbum { album, photos: new }).await?;
                let (added, failed) = each(photos, |id| files.add_to_album(viewer, album, id)).await?;
                done(added.len(), failed, "remove_from_album takes them out again.")
            }
            Arrangement::RemoveFromAlbum => {
                let album = needed(input.album, "an album")?;
                let before = files.those_in_album(viewer, album, &photos).await?;
                work.can_go_back(Back::AddToAlbum { album, photos: before }).await?;
                let (gone, failed) = each(photos, |id| files.remove_from_album(viewer, album, id)).await?;
                done(gone.len(), failed, "add_to_album puts them in again.")
            }
            Arrangement::RenameAlbum => {
                let album = needed(input.album, "an album")?;
                let before = files.albums(viewer).await?.into_iter().find(|other| other.id == album);
                if let Some(before) = &before {
                    work.can_go_back(Back::RenameAlbum { id: album, name: before.name.clone() }).await?;
                }
                files.rename_album(viewer, album, &needed(input.name, "a name")?).await?;
                format!("Done. It was called “{}”.", before.map(|album| album.name).unwrap_or_default())
            }
            Arrangement::SetCover => {
                let album = needed(input.album, "an album")?;
                let cover = needed(photos.first().copied(), "a photo of the album")?;
                let before = files.albums(viewer).await?.into_iter().find(|other| other.id == album);
                files.choose_cover(viewer, album, cover).await?;
                let before = before.and_then(|album| album.cover).map(|cover| format!(" Before, it was {cover}."));
                format!("The album has a new cover.{}", before.unwrap_or_default())
            }
            Arrangement::DeleteAlbum => {
                let album = needed(input.album, "an album")?;
                files.delete_album(viewer, album).await?;
                "The album is deleted. All of its photos are still there.".into()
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
