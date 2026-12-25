use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use futures::StreamExt;
use hub_client::{
    Error, Session,
    protocol::{Audience, FileKind, TreeItem},
};
use hub_sync::place::{Layout, Node, Print};
use uuid::Uuid;

use crate::{Export, Part, Progress, disk};

/// More at once would only make each of them slower.
const AT_ONCE: usize = 4;
const LONGEST_WAIT: Duration = Duration::from_secs(32);

impl Export<'_> {
    /// Photos, videos and files, in the folders that people know from Explorer.
    pub async fn files(&mut self, to: &Path) -> Result<(), Error> {
        let tree = self.session.tree(None).await?;
        let wanted = |item: &TreeItem| item.space != Audience::Home || self.wanted.shared;
        let mut items: HashMap<Uuid, TreeItem> =
            tree.items.into_iter().filter(wanted).map(|item| (item.id, item)).collect();
        let layout = Layout::new(&items, &tree.spaces, |_| None, &HashMap::new(), &HashSet::new());
        let mut places: Vec<(PathBuf, Uuid)> = items.keys().map(|id| (place(&layout, *id), *id)).collect();
        places.sort();

        let all: u64 = items.values().map(|item| item.size).sum();
        let mut done = 0;
        (self.tell)(Progress { part: Part::Files, done, all });
        let mut files = Vec::new();
        for (place, id) in places {
            let Some(item) = items.remove(&id) else { continue };
            let path = to.join(place);
            let folder = if item.kind == FileKind::Folder { Some(path.as_path()) } else { path.parent() };
            tokio::fs::create_dir_all(folder.unwrap_or(to)).await.map_err(disk)?;
            if item.kind != FileKind::Folder {
                files.push((path, item));
            }
        }
        let session = self.session;
        let mut copies = futures::stream::iter(files)
            .map(|(path, item)| async move { (copy(session, &item, &path).await, path, item) })
            .buffer_unordered(AT_ONCE);
        while let Some((copied, path, item)) = copies.next().await {
            match copied {
                Ok(()) => self.outcome.files += 1,
                Err(error) => {
                    let name = path.strip_prefix(to).unwrap_or(&path).display().to_string();
                    self.leave_out(name, error)?;
                }
            }
            done += item.size;
            (self.tell)(Progress { part: Part::Files, done, all });
        }
        Ok(())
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
