//! Photos and files: finding them, putting them in order and taking that back. Nothing here is lost for good, because
//! only people empty the trash.

use std::collections::HashMap;

use hub_files::{Only, Viewer};
use hub_protocol::{
    ChangeFile, DeedKind, Destination, File, FolderPlace, NewAlbum, NewFolder, NewTag, PhotoFacts, PhotoSort, Space,
    ai::Area,
};
use jiff::{
    ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Place, Request, Work, first_words,
    reading::{about, viewer},
    sharing,
};
use crate::{account::WorksFor, clock, unasked::Back};

const USUALLY: usize = 40;
const MOST: usize = 200;

/// Where somebody means. Everything in a chat belongs to everybody at home.
fn space(work: &Work, place: Place) -> Result<Space, Failure> {
    match (place, &work.account.works_for) {
        (Place::Home, _) => Ok(Space::Household),
        (Place::Private, WorksFor::Person { .. }) => Ok(Space::Private),
        (Place::Private, WorksFor::Chat(_) | WorksFor::Home) => {
            Err(Failure("A chat has no private files. Use home.".into()))
        }
    }
}

async fn zone(work: &Work) -> Result<TimeZone, Failure> {
    Ok(clock::zone(&work.account.time_zone().await?))
}

fn is_private(files: &[File]) -> bool {
    files.iter().any(|file| file.space == Space::Private)
}

fn lines(files: &[File], zone: &TimeZone) -> String {
    files.iter().map(|file| format!("- {}\n", about(file, zone))).collect()
}

/// "1 photo" or "3 photos".
fn many(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Kind {
    /// Photos and videos.
    Photos,
    /// Everything else, also the pictures in documents.
    Documents,
}

#[derive(Deserialize, JsonSchema)]
pub struct FindFilesInput {
    /// What photos show, names of people, places, albums or files, or words written in them, such as: Anna with a dog in
    /// Italy. Leave it out to get the newest ones that fit the rest.
    #[serde(default)]
    text: Option<String>,
    /// The first day, such as 2026-07-01. Photos count from when they were taken.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    from: Option<Date>,
    /// The last day.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    to: Option<Date>,
    /// Ids of people who are all in the photo.
    #[serde(default)]
    people: Vec<Uuid>,
    /// Only what is in this album.
    #[serde(default)]
    album: Option<Uuid>,
    #[serde(default)]
    kind: Option<Kind>,
    #[serde(default)]
    place: Option<Place>,
    /// How many to show, up to 200. Usually 40.
    #[serde(default)]
    most: Option<usize>,
}

pub struct FindFiles;

impl Job for FindFiles {
    type Input = FindFilesInput;
    const NAME: &'static str = "find_photos_and_files";
    const ABOUT: &'static str = "Finds photos, videos and files of the home hub by what they show, who is in them, where \
        and when they were taken, their album or their name. The best matches come first. Photos that look similar to the \
        text come after those that really match, so the last ones may be wrong. Pictures, charts and files within \
        documents are found too, with the document and the page they are on. They change only with their document. For \
        what is written in documents, find_text is better.";

    fn title(input: &Self::Input) -> String {
        match input.text.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
            Some(text) => format!("Searching for {}", first_words(text, 60)),
            None => "Browsing photos and files".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let viewer = viewer(work).await?;
        let zone = zone(work).await?;
        let start = |day: Date| zone.to_timestamp(day.at(0, 0, 0, 0));
        let only = Only {
            from: input.from.map(start).transpose()?,
            until: input.to.map(|day| start(day.checked_add(1.day())?)).transpose()?,
            album: input.album,
            people: input.people,
            // Without anything to go by, what is newest is what somebody means.
            photos: input.kind.map(|kind| matches!(kind, Kind::Photos)),
        };
        let place = input.place.map(|place| space(work, place)).transpose()?;
        let text = input.text.unwrap_or_default();
        let files = &work.account.hub.files;
        if text.trim().is_empty() && only.is_everything() {
            let mut recent = files.recent(&viewer).await?;
            recent.retain(|file| place.is_none_or(|place| file.space == place));
            return Ok(Output {
                text: format!("The newest:\n{}", lines(&recent, &zone)),
                private: is_private(&recent),
            });
        }
        let mut found = files.search_only(&viewer, place, &text, &only).await?;
        let all = found.files.len();
        found.files.truncate(input.most.unwrap_or(USUALLY).clamp(1, MOST));
        let mut said = match all {
            0 => "No results.\n".into(),
            _ => lines(&found.files, &zone),
        };
        if all > found.files.len() {
            let more = if all < MOST { all.to_string() } else { format!("at least {all}") };
            said += &format!("[These are {} of {more}.]\n", found.files.len());
        }
        if found.unseen > 0 {
            said += &format!("[The hub has not looked at {} yet.]\n", many(found.unseen as usize, "new photo"));
        }
        Ok(Output { text: said, private: is_private(&found.files) })
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Part {
    /// All albums.
    Albums,
    /// All folders.
    Folders,
    /// What is in one folder, or at the top without a folder.
    Folder,
    Trash,
    /// What the hub did by itself to keep photos in order: albums it made, screenshots, papers and nearly equal photos
    /// it put aside. Each can be undone.
    Order,
}

#[derive(Deserialize, JsonSchema)]
pub struct BrowseFilesInput {
    show: Part,
    /// The id of the folder to look into.
    #[serde(default)]
    folder: Option<Uuid>,
    /// Which files to look at if no folder is given. Both if it is left out.
    #[serde(default)]
    place: Option<Place>,
    /// Leave out so many, to see what comes after them.
    #[serde(default)]
    skip: u32,
}

pub struct BrowseFiles;

impl Job for BrowseFiles {
    type Input = BrowseFilesInput;
    const NAME: &'static str = "browse_files";
    const ABOUT: &'static str = "Shows how photos and files are arranged in the home hub, with the ids to change them: \
        albums, folders, what is in a folder, the trash, and how the hub organized photos automatically.";

    fn title(input: &Self::Input) -> String {
        match input.show {
            Part::Albums => "Checking the albums",
            Part::Folders | Part::Folder => "Checking the files",
            Part::Trash => "Checking the trash",
            Part::Order => "Checking what was organized",
        }
        .into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let viewer = viewer(work).await?;
        let zone = zone(work).await?;
        let files = &work.account.hub.files;
        let place = input.place.map(|place| space(work, place)).transpose()?;
        let fits = |space: Space| place.is_none_or(|place| place == space);
        let mut rows: Vec<(Space, String)> = Vec::new();
        match input.show {
            Part::Albums => {
                let albums = files.albums(&viewer).await?.into_iter().map(|album| {
                    let count = many(album.count as usize, "photo");
                    (album.space, format!("“{}” ({count}, {}, id {})", album.name, whose(album.space), album.id))
                });
                rows.extend(albums);
                rows.extend(files.albums_elsewhere().await?.into_iter().map(|album| {
                    let count = many(album.count as usize, "photo");
                    let home = album.home.map(|home| home.name).unwrap_or_default();
                    let whose = format!("shared by the home “{home}”, nothing in it can be changed");
                    (Space::Household, format!("“{}” ({count}, {whose}, id {})", album.name, album.id))
                }));
            }
            Part::Folders => {
                let folders = files.folders(&viewer).await?;
                let mut paths: Vec<_> = folders.iter().map(|folder| (path(&folders, folder), folder)).collect();
                paths.sort_by(|a, b| a.0.cmp(&b.0));
                let line = |(path, folder): (String, &FolderPlace)| {
                    (folder.space, format!("{path} ({}, id {})", whose(folder.space), folder.id))
                };
                rows.extend(paths.into_iter().map(line));
            }
            Part::Folder => {
                let spaces = match input.folder {
                    Some(folder) => vec![files.file(&viewer, folder).await?.space],
                    // To a chat both are the same.
                    None if !matches!(work.account.works_for, WorksFor::Person { .. }) => vec![Space::Household],
                    None => [Space::Household, Space::Private].into_iter().filter(|space| fits(*space)).collect(),
                };
                for space in spaces {
                    let inside = files.list(&viewer, space, input.folder, input.skip.into()).await?;
                    rows.extend(inside.iter().map(|file| (space, about(file, &zone))));
                }
            }
            Part::Trash => {
                rows.extend(files.trash(&viewer).await?.iter().map(|file| (file.space, about(file, &zone))));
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
                    rows.push((deed.space, line));
                }
            }
        }
        rows.retain(|(space, _)| fits(*space) || input.folder.is_some());
        if !matches!(input.show, Part::Folder) {
            rows.drain(..rows.len().min(input.skip as usize));
        }
        if rows.is_empty() {
            return Ok("It's empty.".into());
        }
        let all = rows.len();
        rows.truncate(MOST);
        let mut text: String = rows.iter().map(|(_, line)| format!("- {line}\n")).collect();
        if all > MOST {
            text += &format!("[There are more. Go on with skip {}.]\n", input.skip as usize + MOST);
        }
        Ok(Output { text, private: rows.iter().any(|(space, _)| *space == Space::Private) })
    }
}

fn whose(space: Space) -> &'static str {
    if space == Space::Private { "private" } else { "home" }
}

/// Such as "House/Insurance".
fn path(folders: &[FolderPlace], folder: &FolderPlace) -> String {
    let by_id: HashMap<Uuid, &FolderPlace> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let above = |folder: &&FolderPlace| folder.parent.and_then(|id| by_id.get(&id).copied());
    let mut names: Vec<&str> = std::iter::successors(Some(folder), above).map(|folder| &*folder.name).collect();
    names.reverse();
    names.join("/")
}

/// Asks before the family sees something private, and before a conversation that knows something private writes where
/// the family reads.
fn before_changing(work: &Work, touched: &[File], reaches_home: bool, what: String) -> Option<Request> {
    let private: Vec<&File> = touched.iter().filter(|file| file.space == Space::Private).collect();
    let names = |files: &[&File]| {
        let names: Vec<&str> = files.iter().take(20).map(|file| &*file.name).collect();
        let more = if files.len() > 20 { format!("\nand {} more", files.len() - 20) } else { String::new() };
        names.join("\n") + &more
    };
    if reaches_home && !private.is_empty() {
        return Some(Request {
            keys: vec!["files:share".into()],
            question: format!("Share {} with everyone at home?", many(private.len(), "file")),
            details: names(&private),
            can_always: false,
            always: None,
        });
    }
    let at_home = reaches_home || touched.iter().any(|file| file.space == Space::Household);
    if !at_home {
        return None;
    }
    let all: Vec<&File> = touched.iter().collect();
    sharing(work, "Change photos or files that everyone at home can see?", format!("{what}\n{}", names(&all)))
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
    /// Into another folder, or between home and private.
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
    /// Instead of a folder: the top of the files of the home or of the private ones.
    #[serde(default)]
    place: Option<Place>,
}

impl ChangeFilesInput {
    async fn destination(&self, work: &Work, viewer: &Viewer) -> Result<Destination, Failure> {
        Ok(match self.folder {
            Some(folder) => {
                let space = work.account.hub.files.file(viewer, folder).await?.space;
                Destination { space, parent: Some(folder) }
            }
            None => Destination { space: space(work, needed(self.place, "a folder or a place")?)?, parent: None },
        })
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
    const ABOUT: &'static str = "Renames, moves, copies and trashes photos, files and folders of the home hub, restores them from the trash, and creates folders. Moving to home shares something with everyone at home, moving to \
        private takes it away from the others. Only people can delete for good. If someone asked for it, do it and \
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
        let reaches_home = input.has_destination() && input.destination(work, &viewer).await?.space == Space::Household;
        let mut what = Self::title(input);
        if let Some(name) = &input.name {
            what += &format!(": {name}");
        }
        Ok(before_changing(work, &touched, reaches_home, what))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let viewer = &viewer(work).await?;
        let zone = zone(work).await?;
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
                let to = input.destination(work, viewer).await?;
                // Where each was, so that it can go back there.
                let mut before = String::new();
                for file in those(work, viewer, ids).await {
                    let folder = file.parent.map_or("at the top".into(), |folder| format!("in folder {folder}"));
                    before += &format!("\n{} was {folder} of {}", file.id, whose(file.space));
                    let to = Destination { space: file.space, parent: file.parent };
                    work.can_go_back(Back::MoveFile { id: file.id, to }).await?;
                }
                let change = || ChangeFile { move_to: Some(to), whole: true, ..Default::default() };
                let (moved, failed) = each(ids, |id| files.change(viewer, id, change())).await?;
                (moved, failed, format!("To undo it, move them back to where they were:{before}"))
            }
            FileChange::Copy => {
                let to = input.destination(work, viewer).await?;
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
                let Destination { space, parent } = input.destination(work, viewer).await?;
                let name = needed(input.name, "a name")?;
                let folder = files.create_folder(viewer, NewFolder { space, parent, name, keep_out_of_photos: false });
                let folder = folder.await?;
                work.can_go_back(Back::ToTrash { id: folder.id }).await?;
                (vec![folder], String::new(), "The folder is empty.".into())
            }
        };
        let text = format!("Done with {}:\n{}{hint}{failed}", changed.len(), lines(&changed, &zone));
        Ok(Output { text, private: is_private(&changed) })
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
    /// The photos themselves stay.
    DeleteAlbum,
    /// Says that a person is in the photos.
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
    /// Takes back something the hub did by itself, see browse_files.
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
    /// Where a new album belongs. An album of the home only holds photos of the home.
    #[serde(default)]
    place: Option<Place>,
    /// The id of the person.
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
        screenshots and pictures of papers out, chooses the best of nearly equal photos, and undoes what the hub did automatically. The hub learns from it. Look at the photos you found with find_photos_and_files before you put \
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
        let mut at_home = touched.iter().any(|file| file.space == Space::Household);
        at_home |= input.change == Arrangement::CreateAlbum && input.place == Some(Place::Home);
        if let Some(album) = input.album {
            let albums = files.albums(&viewer).await?;
            at_home |= albums.iter().any(|other| other.id == album && other.space == Space::Household);
        }
        if let Some(done) = input.done {
            let deeds = files.deeds(&viewer).await?;
            at_home |= deeds.iter().any(|deed| deed.id == done && deed.space == Space::Household);
        }
        Ok(before_changing(work, &[], at_home, Self::title(input)))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let viewer = &viewer(work).await?;
        let files = &work.account.hub.files;
        let photos = &input.photos;
        let done =
            |count: usize, failed: String, hint: &str| format!("Done with {}. {hint}{failed}", many(count, "photo"));
        let text = match input.change {
            Arrangement::CreateAlbum => {
                let space = space(work, needed(input.place, "a place")?)?;
                let name = needed(input.name, "a name")?;
                let album = files.create_album(viewer, NewAlbum { space, name }).await?;
                work.can_go_back(Back::RemoveAlbum { id: album.id }).await?;
                let made = format!("Made the album “{}” in {}, id {}.", album.name, whose(space), album.id);
                if photos.is_empty() {
                    return Ok(Output { text: made, private: space == Space::Private });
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
            Arrangement::DeleteAlbum => {
                let album = needed(input.album, "an album")?;
                files.delete_album(viewer, album).await?;
                "The album is deleted. All of its photos are still there.".into()
            }
            Arrangement::TagPerson => {
                let person = needed(input.person, "a person")?;
                let tag = || NewTag { person, home: None, name: String::new(), face: None };
                let (tags, failed) = each(photos, |id| files.add_tag(viewer, id, tag())).await?;
                done(tags.len(), failed, "untag_person undoes it.")
            }
            Arrangement::UntagPerson => {
                let person = needed(input.person, "a person")?;
                let untag = |id| async move {
                    for tag in files.tags(viewer, id).await? {
                        if tag.tag.person == person && tag.tag.home.is_none() {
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
