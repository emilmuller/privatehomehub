//! The files that were brought to this computer because somebody opened them.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{App, Global, Task};
use hub_client::{Error, protocol::safe_name};
use uuid::Uuid;

use crate::{Account, online};

const NAME: &str = "homehub-open-";

/// The folder with what is open. Only the person using the computer can look into it, and it goes when the app closes
/// or somebody else signs in.
struct Opened {
    user: Uuid,
    folder: PathBuf,
}

impl Global for Opened {}

/// Has a file brought here. Changes to it do not go back to the hub, so it can only be read.
pub(super) fn bring<F>(
    id: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<PathBuf, Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let folder = folder(cx).join(id.to_string());
    let there = folder.join(safe_name(name));
    online(cx, async move {
        if !there.exists() {
            make_private(folder.parent().expect("it is inside of ours"))?;
            std::fs::create_dir_all(&folder)?;
            fetch(there.clone()).await?;
            let mut rights = std::fs::metadata(&there)?.permissions();
            rights.set_readonly(true);
            std::fs::set_permissions(&there, rights)?;
        }
        Ok(there)
    })
}

fn folder(cx: &mut App) -> PathBuf {
    let user = cx.global::<Account>().me.user_id;
    if let Some(opened) = cx.try_global::<Opened>() {
        if opened.user == user {
            return opened.folder.clone();
        }
        remove(&opened.folder);
    } else {
        cx.on_app_quit(|cx| {
            remove(&cx.global::<Opened>().folder);
            async {}
        })
        .detach();
        remove_forgotten();
    }
    let folder = std::env::temp_dir().join(format!("{NAME}{}", Uuid::new_v4()));
    cx.set_global(Opened { user, folder: folder.clone() });
    folder
}

fn make_private(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    // On Windows, everybody has their own folder for temporary files.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

fn remove(folder: &Path) {
    // Windows does not delete what can only be read.
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(file.path()).into_iter().flatten().flatten() {
            if let Ok(meta) = file.metadata() {
                let mut rights = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false, reason = "it is deleted right after")]
                rights.set_readonly(false);
                let _ = std::fs::set_permissions(file.path(), rights);
            }
        }
    }
    let _ = std::fs::remove_dir_all(folder);
}

/// What an app that crashed left behind. Another one that is running may still need younger folders.
fn remove_forgotten() {
    const OLD: Duration = Duration::from_secs(24 * 60 * 60);
    for entry in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(NAME);
        let age = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok());
        if ours && age.is_some_and(|age| age > OLD) {
            remove(&entry.path());
        }
    }
}
