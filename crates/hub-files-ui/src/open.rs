//! Opens a file with whatever program somebody likes to use for it.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{App, Global, Task};
use hub_app::{Account, online};
use hub_client::{Error, protocol::File};
use uuid::Uuid;

const NAME: &str = "homehub-open-";

/// The folder with what is open. Only the person using the computer can look into it, and it goes when the app closes
/// or somebody else signs in.
struct Opened {
    user: Uuid,
    folder: PathBuf,
}

impl Global for Opened {}

/// Programs, and what makes them run. Those are saved instead, so that nothing starts with a single click.
const PROGRAMS: [&str; 24] = [
    "exe", "com", "bat", "cmd", "msi", "msix", "ps1", "vbs", "js", "jse", "wsf", "hta", "scr", "lnk", "url", "reg",
    "jar", "cpl", "app", "command", "sh", "desktop", "appimage", "run",
];

pub fn is_program(name: &str) -> bool {
    // Windows leaves out dots and spaces at the end.
    let ending = name.trim_end_matches(['.', ' ']).rsplit_once('.').map_or("", |(_, ending)| ending);
    PROGRAMS.iter().any(|program| ending.eq_ignore_ascii_case(program))
}

/// Brings a file here and opens it. Changes to it do not go back to the hub, so it can only be read.
pub fn open(file: &File, cx: &mut App) -> Task<Result<(), Error>> {
    let folder = folder(cx).join(file.id.to_string());
    // The hub never sends anything else, but a name that leads somewhere else would be a disaster.
    let name = Path::new(&file.name).file_name().unwrap_or_default();
    let path = folder.join(name);
    let (session, id) = (Account::session(cx), file.id);
    let there = path.clone();
    let ready: Task<Result<(), Error>> = online(cx, async move {
        if !there.exists() {
            make_private(folder.parent().expect("it is inside of ours"))?;
            std::fs::create_dir_all(&folder)?;
            session.download(id, &there).await?;
            let mut rights = std::fs::metadata(&there)?.permissions();
            rights.set_readonly(true);
            std::fs::set_permissions(&there, rights)?;
        }
        Ok(())
    });
    cx.spawn(async move |cx| {
        ready.await?;
        cx.update(|cx| cx.open_with_system(&path));
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_known_by_their_ending() {
        assert!(is_program("Free game.EXE"));
        assert!(is_program("invoice.pdf.exe. "));
        assert!(!is_program("invoice.exe.pdf"));
        assert!(!is_program("exe"));
    }
}
