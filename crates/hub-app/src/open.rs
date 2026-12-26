//! Opens a file: a text in the app, and everything else with whatever program somebody likes to use for it.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{App, Global, Task};
use hub_client::{Error, protocol::free_name};
use hub_ui::is_text;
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

/// Longer texts are for other programs.
pub const LONGEST_TEXT: u64 = 4 << 20;

/// Shows a text in a window of the app, by an id of its own, its name and where it is on this computer. The app sets it.
pub struct ShowText(pub fn(Uuid, &str, PathBuf, &mut App));

impl Global for ShowText {}

/// Programs, and what makes them run. The system never gets those to open, so that nothing starts with a single click.
const PROGRAMS: [&str; 24] = [
    "exe", "com", "bat", "cmd", "msi", "msix", "ps1", "vbs", "js", "jse", "wsf", "hta", "scr", "lnk", "url", "reg",
    "jar", "cpl", "app", "command", "sh", "desktop", "appimage", "run",
];

/// Whether the system would run a file with this name instead of showing it.
pub fn is_program(name: &str) -> bool {
    // Windows leaves out dots and spaces at the end.
    let ending = name.trim_end_matches(['.', ' ']).rsplit_once('.').map_or("", |(_, ending)| ending);
    PROGRAMS.iter().any(|program| ending.eq_ignore_ascii_case(program))
}

/// Whether a file with this name can be opened. Programs can only be saved, but the app shows the text of those that are
/// one.
pub fn can_open(name: &str) -> bool {
    is_text(name) || !is_program(name)
}

/// Has a file brought here by `fetch` and opens it. Ask [`can_open`] first.
pub fn open<F>(
    id: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<(), Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let show = cx.try_global::<ShowText>().map(|show| show.0).filter(|_| is_text(name));
    let Some(show) = show else { return open_elsewhere(id, name, fetch, cx) };
    let (ready, name) = (bring(id, name, fetch, cx), name.to_owned());
    cx.spawn(async move |cx| {
        let path = ready.await?;
        let is_long = std::fs::metadata(&path).is_ok_and(|about| about.len() > LONGEST_TEXT);
        cx.update(|cx| match is_long && !is_program(&name) {
            true => cx.open_with_system(&path),
            false => show(id, &name, path, cx),
        });
        Ok(())
    })
}

/// The same with the program that this computer has for it. Not for programs, see [`is_program`].
pub fn open_elsewhere<F>(
    id: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<(), Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let ready = bring(id, name, fetch, cx);
    cx.spawn(async move |cx| {
        let path = ready.await?;
        cx.update(|cx| cx.open_with_system(&path));
        Ok(())
    })
}

/// Has a file brought here. Changes to it do not go back to the hub, so it can only be read.
fn bring<F>(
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

/// Names come from other people, so they must not lead anywhere or mean something to the system.
pub fn safe_name(name: &str) -> String {
    let name = hub_client::protocol::file_name(name);
    if name.is_empty() { "File".into() } else { name }
}

/// A place in a folder for each of these, without writing over anything.
pub fn free_paths<'a>(folder: &Path, names: impl IntoIterator<Item = &'a str>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for name in names {
        let is_taken = |name: &str| {
            let path = folder.join(name);
            path.exists() || paths.contains(&path)
        };
        let name = free_name(&safe_name(name), false, is_taken);
        paths.push(folder.join(name));
    }
    paths
}

pub fn free_path(folder: &Path, name: &str) -> PathBuf {
    folder.join(free_name(&safe_name(name), false, |name| folder.join(name).exists()))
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
        assert!(can_open("invoice.pdf") && can_open("backup.sh") && !can_open("game.exe") && !can_open("a.sh.lnk"));
    }

    #[test]
    fn files_with_the_same_name_do_not_replace_each_other() {
        let folder = std::env::temp_dir().join(format!("hub-free-paths-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("photo.jpg"), "there already").unwrap();
        let paths = free_paths(&folder, ["photo.jpg", "photo.jpg", "README"]);
        assert_eq!(paths, ["photo (2).jpg", "photo (3).jpg", "README"].map(|name| folder.join(name)));
        assert_eq!(free_path(&folder, "photo.jpg"), paths[0]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn names_lead_nowhere() {
        assert_eq!(safe_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_name("note.txt:hidden"), "note.txt_hidden");
        assert_eq!(safe_name(".."), "File");
    }
}
