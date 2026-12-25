//! Whoever takes a screenshot wants to do something with it: the pill has it for a moment, to send it, to save it at home
//! or to ask the assistant about it. The system takes it, as always. This only looks at the folder where it puts them,
//! and nothing leaves the computer before somebody chooses that.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime},
};

use gpui_kit::{App, RenderImage, SharedString, Task};
use hub_app::{Deed, Front, Live, LiveAbout, Says, keep, show_live, shows_live};
use hub_ui::Icon;
use image::Frame;
use notify::{EventKind, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::send_to;

/// The folder of the home where they are saved.
const FOLDER: &str = "Screenshots";
/// Whoever did not do anything with it by then only wanted to have it.
const LARGE: Duration = Duration::from_secs(9);
/// One that is older was put there by something else, such as a sync.
const FRESH: Duration = Duration::from_secs(20);
/// How long the system may take to write it, and how often to look.
const TRIES: usize = 20;
const TRY: Duration = Duration::from_millis(120);

/// Keeps an eye on the folder for as long as somebody is signed in.
struct Screenshots {
    _watching: Task<()>,
}

pub fn start(cx: &mut App) {
    keep(cx, |cx| {
        let watching = cx.spawn(async move |_, cx| {
            let Some(folder) = folder() else { return };
            let (say, mut said) = mpsc::unbounded_channel();
            let heard = move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else { return };
                if matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                    for path in event.paths {
                        let _ = say.send(path);
                    }
                }
            };
            let watcher = notify::recommended_watcher(heard).and_then(|mut watcher| {
                // The system only makes the folder for the first one, so until then this watches the one around it.
                let there = if folder.is_dir() { folder.as_path() } else { folder.parent().unwrap_or(&folder) };
                watcher.watch(there, RecursiveMode::NonRecursive).map(|()| watcher)
            });
            let mut watcher = match watcher {
                Ok(watcher) => watcher,
                Err(error) => return tracing::warn!(%error, "screenshots are not noticed"),
            };
            let mut seen = HashSet::new();
            while let Some(path) = said.recv().await {
                if path == folder {
                    let _ = watcher.watch(&folder, RecursiveMode::NonRecursive);
                    // The first one can be there already.
                    let first = std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|entry| entry.path());
                    for path in first.collect::<Vec<_>>() {
                        look_at(path, &folder, &mut seen, cx).await;
                    }
                    continue;
                }
                look_at(path, &folder, &mut seen, cx).await;
            }
        });
        Screenshots { _watching: watching }
    });
}

async fn look_at(path: PathBuf, folder: &Path, seen: &mut HashSet<PathBuf>, cx: &mut gpui_kit::AsyncApp) {
    if !is_one(&path, folder) || !cx.update(|cx| shows_live(LiveAbout::Screenshots, cx)) || !seen.insert(path.clone()) {
        return;
    }
    let executor = cx.background_executor().clone();
    let picture = {
        let path = path.clone();
        cx.background_executor().spawn(async move {
            for _ in 0..TRIES {
                // Half of it is no picture yet.
                if let Some(picture) = small(&path) {
                    return Some(picture);
                }
                executor.timer(TRY).await;
            }
            None
        })
    };
    if let Some(picture) = picture.await {
        cx.update(|cx| show(path, picture, cx));
    }
}

/// Whether somebody took it at this moment.
fn is_one(path: &Path, folder: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let is_fresh = || {
        let made = path.metadata().and_then(|about| about.created().or_else(|_| about.modified()));
        made.is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() < FRESH)
    };
    // On a Mac they lie on the desktop, among everything else.
    let is_called_so = !cfg!(target_os = "macos") || has_name_of_one(&name);
    path.parent() == Some(folder)
        && ["png", "jpg", "jpeg"].contains(&ending.as_str())
        && !name.starts_with('.')
        && is_called_so
        && is_fresh()
}

/// What the system calls them there always ends in the time, in every language.
fn has_name_of_one(name: &str) -> bool {
    let digits = name.chars().filter(char::is_ascii_digit).count();
    digits >= 11
}

/// As small as the pill needs it.
fn small(path: &Path) -> Option<Arc<RenderImage>> {
    let whole = image::open(path).ok()?;
    let mut pixels = whole.thumbnail(160, 160).into_rgba8();
    // The graphics card wants blue first.
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

fn show(path: PathBuf, picture: Arc<RenderImage>, cx: &mut App) {
    let id = SharedString::from(format!("screenshot {}", path.display()));
    let deed = |name: &'static str, icon, then: fn(PathBuf, &mut App)| {
        let path = path.clone();
        Deed { name: name.into(), icon: Some(icon), then: Rc::new(move |cx: &mut App| then(path.clone(), cx)) }
    };
    let deeds = vec![
        deed("Send", Icon::Send, |path, cx| send_to::ask(vec![path], cx)),
        deed("Ask your assistant", Icon::Assistant, |path, cx| hub_chat_ui::ask_about(vec![path], cx)),
        deed("Save to Files", Icon::Upload, |path, cx| hub_files_ui::save(vec![path], Some(FOLDER), cx)),
    ];
    let open = {
        let path = path.clone();
        move |cx: &mut App| cx.open_with_system(&path)
    };
    let can_drag = cfg!(any(target_os = "windows", target_os = "macos"));
    let says = Says::openly("Screenshot", if can_drag { "Drag it into any app" } else { "Saved on this computer" });
    let live = Live {
        large_for: LARGE,
        deeds,
        file: Some(path.clone()),
        ..Live::new(id, LiveAbout::Screenshots, Front::Picture(picture), says, open)
    };
    show_live(live, cx);
}

/// Where the system puts them.
fn folder() -> Option<PathBuf> {
    // To try it out without the pictures of whoever does.
    if let Some(folder) = std::env::var_os("HOMEHUB_SCREENSHOTS") {
        return Some(folder.into());
    }
    #[cfg(windows)]
    {
        hub_ui::screenshots_folder()
    }
    #[cfg(target_os = "macos")]
    {
        let chosen =
            std::process::Command::new("defaults").args(["read", "com.apple.screencapture", "location"]).output();
        let chosen = chosen.ok().filter(|chosen| chosen.status.success()).map(|chosen| chosen.stdout);
        let chosen = chosen.map(|chosen| PathBuf::from(String::from_utf8_lossy(&chosen).trim()));
        chosen.filter(|chosen| chosen.is_absolute()).or_else(dirs::desktop_dir)
    }
    #[cfg(target_os = "linux")]
    {
        // Both GNOME and KDE.
        Some(dirs::picture_dir()?.join("Screenshots"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_names_that_a_mac_gives_them() {
        assert!(has_name_of_one("Screenshot 2026-12-25 at 18.04.31.png"));
        assert!(has_name_of_one("Skjermbilde 2026-12-25 kl. 9.04.31.png"));
        assert!(!has_name_of_one("Budget 2026.png"));
    }
}
