use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use futures::StreamExt;
use hub_client::{
    Error, Session,
    protocol::{
        Audience, FileKind, History, NewTag, TreeItem,
        data::{FileCopy, FilesCopy, FolderCopy},
    },
};
use hub_sync::place::{Layout, Node, Print};
use uuid::Uuid;

use crate::{Export, Part, Progress, data::Table, disk, texts::moment};

/// More at once would only make each of them slower.
const AT_ONCE: usize = 4;
const LONGEST_WAIT: Duration = Duration::from_secs(32);

impl Export<'_> {
    /// Where everything goes, in the folders that people know from Explorer.
    pub async fn layout(&self) -> Result<Vec<Placed>, Error> {
        let tree = self.session.tree(None).await?;
        let wanted = |item: &TreeItem| item.space != Audience::Home || self.wanted.shared;
        let items: HashMap<Uuid, TreeItem> =
            tree.items.into_iter().filter(wanted).map(|item| (item.id, item)).collect();
        let layout = Layout::new(&items, &tree.spaces, |_| None, &HashMap::new(), &HashSet::new());
        let mut places: Vec<_> =
            items.into_values().map(|item| Placed { path: place(&layout, item.id), item }).collect();
        places.sort_by(|one, other| one.path.cmp(&other.path));
        Ok(places)
    }

    /// Photos, videos and files. Returns what is there now.
    pub async fn files<'a>(&mut self, to: &Path, places: &'a [Placed]) -> Result<Vec<&'a Placed>, Error> {
        let all: u64 = places.iter().map(|place| place.item.size).sum();
        let mut done = 0;
        (self.tell)(Progress { part: Part::Files, done, all });
        let mut files = Vec::new();
        let mut there = Vec::new();
        for place in places {
            let path = to.join(&place.path);
            let is_folder = place.item.kind == FileKind::Folder;
            let folder = if is_folder { Some(path.as_path()) } else { path.parent() };
            tokio::fs::create_dir_all(folder.unwrap_or(to)).await.map_err(disk)?;
            match is_folder {
                true => there.push(place),
                false => files.push((path, place)),
            }
        }
        let session = self.session;
        let mut copies = futures::stream::iter(files)
            .map(|(path, place)| async move { (copy(session, &place.item, &path).await, place) })
            .buffer_unordered(AT_ONCE)
            .boxed();
        while let Some((copied, place)) = copies.next().await {
            match copied {
                Ok(()) => {
                    self.outcome.files += 1;
                    there.push(place);
                }
                Err(error) => self.leave_out(place.path.display().to_string(), error)?,
            }
            done += place.item.size;
            (self.tell)(Progress { part: Part::Files, done, all });
        }
        there.sort_by(|one, other| one.path.cmp(&other.path));
        Ok(there)
    }

    /// What the hub knows about them that the files do not say themselves. For people it is a table in the folder `to`.
    pub async fn about_files(&mut self, files: Vec<&Placed>, to: &Path) -> Result<FilesCopy, Error> {
        let me = self.session.me().await?.person.id;
        let albums: HashMap<Uuid, String> =
            self.session.albums().await?.into_iter().map(|album| (album.id, album.name)).collect();
        let people = Names::load(self.session).await?;
        let session = self.session;
        let known = futures::stream::iter(&files)
            .map(|place| async move { (place, session.details(place.item.id).await) })
            .buffered(AT_ONCE * 2)
            .boxed();
        let known: Vec<_> = known.collect().await;

        let tops = self.tops().await?;
        let own = tops.into_iter().find(|(of, _)| *of == Audience::Private).map(|(_, name)| name);
        let mut copy = FilesCopy { own: own.unwrap_or_default(), ..FilesCopy::default() };
        let mut table = Table::new(&["File", "Taken", "Place", "Albums", "People", "Hearts", "Comments"]);
        // Letters and the like are no photos to look at, and neither is what is in the folders inside.
        let mut kept_out: Vec<&Path> = Vec::new();
        for (place, details) in known {
            let path = written(&place.path);
            let details = match details {
                Ok(details) => details,
                Err(error) => {
                    self.leave_out(path, error)?;
                    continue;
                }
            };
            let file = &details.file;
            let is_kept_out = kept_out.iter().any(|folder| place.path.starts_with(folder));
            if file.kind == FileKind::Folder {
                copy.folders.push(FolderCopy { path, keep_out_of_photos: file.keep_out_of_photos });
                if file.keep_out_of_photos {
                    kept_out.push(&place.path);
                }
                continue;
            }
            if is_kept_out || !matches!(file.kind, FileKind::Photo | FileKind::Video) {
                copy.files.push(FileCopy { id: file.id, path, photo: None });
                continue;
            }
            let own = details.talk.comments.iter().filter(|comment| comment.author.id == me);
            let mut in_albums: Vec<String> =
                details.albums.iter().filter_map(|album| albums.get(album)).cloned().collect();
            in_albums.sort_unstable();
            let tagged = details.tags.iter().filter(|tag| tag.confirmed).map(|tag| people.of(&tag.tag));
            let mut tagged: Vec<String> = tagged.filter(|name| !name.is_empty()).collect();
            tagged.sort_unstable();
            let comments = details.talk.comments.iter().map(|said| format!("{}: {}", said.author.name, said.text));
            let hearts = details.talk.hearts.iter().map(|who| who.name.clone());
            table.add([
                path.clone(),
                moment(file.taken_at),
                file.location.clone(),
                in_albums.join(", "),
                tagged.join(", "),
                hearts.collect::<Vec<_>>().join(", "),
                comments.collect::<Vec<_>>().join("\n"),
            ]);
            let photo = History {
                taken_at: Some(file.taken_at),
                place: file.place,
                caption: own.map(|comment| comment.text.as_str()).collect::<Vec<_>>().join("\n"),
                loved: details.talk.is_loved_by(me),
                albums: in_albums,
                people: tagged,
                part_of: None,
                is_complete: true,
            };
            copy.files.push(FileCopy { id: file.id, path, photo: Some(photo) });
        }
        if !table.is_empty() {
            self.write(to.join("Photos.csv"), table.written()).await?;
        }
        Ok(copy)
    }
}

/// Something with its place in the folder of the export.
pub struct Placed {
    pub path: PathBuf,
    pub item: TreeItem,
}

/// The same on every system.
fn written(path: &Path) -> String {
    path.iter().map(|step| step.to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// What people are called.
struct Names(HashMap<Uuid, String>);

impl Names {
    async fn load(session: &Session) -> Result<Self, Error> {
        let home = session.people().await?.into_iter().map(|one| (one.person.id, one.person.name));
        let contacts = session.contacts().await?.contacts.into_iter().map(|contact| (contact.id, contact.name));
        Ok(Self(contacts.chain(home).collect()))
    }

    fn of(&self, tag: &NewTag) -> String {
        if tag.name.is_empty() { self.0.get(&tag.who.id()).cloned().unwrap_or_default() } else { tag.name.clone() }
    }
}

/// Where something goes, from the folder of the export on.
fn place(layout: &Layout, id: Uuid) -> PathBuf {
    let mut names = Vec::new();
    let mut node = Node::Item(id);
    while let Some(spot) = layout.spots.get(&node) {
        names.push(spot.name.as_str());
        node = spot.parent;
    }
    names.iter().rev().collect()
}

async fn copy(session: &Session, item: &TreeItem, to: &Path) -> Result<(), Error> {
    // It only has its name once it is complete.
    if tokio::fs::metadata(to).await.is_ok_and(|there| there.is_file() && there.len() == item.size) {
        return Ok(());
    }
    download(session, item.id, to).await?;
    let mut file = tokio::fs::File::open(to).await.map_err(disk)?;
    let found = hub_client::fingerprint(&mut file).await.map_err(disk)?;
    drop(file);
    if Print::of(item).is_some_and(|wanted| wanted.0 != *found.as_bytes()) {
        // Somebody changed it in this very moment. The next try gets it.
        tokio::fs::remove_file(to).await.map_err(disk)?;
        return Err(Error::Protocol);
    }
    // Programs put photos in order by this. Some disks do not know such days, which is no reason to stop.
    let (path, at) = (to.to_owned(), SystemTime::try_from(item.taken_at).unwrap_or(SystemTime::UNIX_EPOCH));
    let marked = move || std::fs::File::options().write(true).open(path)?.set_modified(at);
    if let Ok(Err(error)) = tokio::task::spawn_blocking(marked).await {
        tracing::debug!("A file does not say when it is from: {error}");
    }
    Ok(())
}

/// An export takes hours if there is much to copy, and somewhere in between the network is gone for a moment.
async fn download(session: &Session, id: Uuid, to: &Path) -> Result<(), Error> {
    let mut wait = Duration::from_secs(1);
    loop {
        match session.download(id, to).await {
            Err(Error::Unreachable) if wait <= LONGEST_WAIT => tokio::time::sleep(wait).await,
            other => return other,
        }
        wait *= 2;
    }
}
