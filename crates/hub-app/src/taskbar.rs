//! Each part of the app has its own place on the taskbar of Windows, and can be pinned there. Its icon says what is new
//! and how far something is, and its menu does things right away, also when the app does not run.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use gpui_kit::{App, SharedString, Window};
use hub_ui::{
    Going, Icon, Sign, TaskbarGroup, TaskbarMarks, TaskbarTask, icon_file, icon_file_changed, set_taskbar_group,
    set_taskbar_marks, set_taskbar_tasks,
};

use crate::{
    Badges, all_doing,
    doing::{Doing, when_doing},
    section::when_badges,
    windows::{app_id, section_of, thing, when_shown, windows_and_what_they_show},
};

/// What the program takes to open something, before its key.
pub const OPEN: &str = "--open";

/// Something to do right away, from the menu of an icon.
pub struct Quick {
    pub name: String,
    pub icon: Icon,
    /// What the program takes to do it.
    pub ask: String,
}

pub(crate) fn init(cx: &mut App) {
    if cfg!(target_os = "windows") {
        when_badges(mark_all, cx);
        when_doing(mark_all, cx);
        when_shown(mark_all, cx);
    }
}

/// Puts a window with the others that show the thing with this key, or something in it.
pub(crate) fn join(key: &str, window: &Window, cx: &mut App) {
    if !cfg!(target_os = "windows") {
        return;
    }
    let Some(whole) = thing(key, cx) else { return };
    let Sign::Icon(icon) = whole.sign else { return };
    let ready = || -> io::Result<()> {
        let icon = icon_path(icon, cx)?;
        let command = format!("\"{}\" {OPEN} {key}", std::env::current_exe()?.display());
        let group = TaskbarGroup { id: &group(Some(key)), name: &whole.title, command: &command, icon: &icon };
        set_taskbar_group(&group, window);
        Ok(())
    };
    if let Err(error) = ready() {
        tracing::warn!(%error, "a window has no place of its own on the taskbar");
    }
}

/// Fills the menus on the taskbar: those of the things with these keys, and the one of the app itself, which has none.
pub fn fill_taskbar_menus(menus: Vec<(Option<&'static str>, Vec<Quick>)>, cx: &App) {
    if !cfg!(target_os = "windows") {
        return;
    }
    let task = |quick: Quick| -> io::Result<_> {
        Ok(TaskbarTask { icon: icon_path(quick.icon, cx)?, name: quick.name, arguments: quick.ask })
    };
    let menu = |(key, menu): (Option<&str>, Vec<Quick>)| -> io::Result<_> {
        Ok((group(key), menu.into_iter().map(task).collect::<io::Result<_>>()?))
    };
    match menus.into_iter().map(menu).collect::<io::Result<_>>() {
        Ok(menus) => set_taskbar_tasks(menus),
        Err(error) => tracing::warn!(%error, "the icons on the taskbar have no menus"),
    }
}

/// The id of the windows that show the thing with this key.
fn group(key: Option<&str>) -> String {
    match key {
        Some(key) => format!("{}.{}", app_id(), key.replace(':', "-")),
        None => app_id().into(),
    }
}

/// An icon as a file, which is what Windows wants.
fn icon_path(icon: Icon, cx: &App) -> io::Result<PathBuf> {
    let folder = crate::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    let path = folder.join("icons").join(format!("{}.ico", icon.name()));
    let picture = icon_file(icon, cx).ok_or_else(|| io::Error::other("the icon cannot be painted"))?;
    let before = fs::read(&path).ok();
    if before.as_ref() != Some(&picture) {
        fs::create_dir_all(path.parent().unwrap_or(Path::new("")))?;
        fs::write(&path, picture)?;
        // An update can bring a new drawing. What is pinned leads to the same file, so that has to stay where it is.
        if before.is_some() {
            icon_file_changed(&path);
        }
    }
    Ok(path)
}

/// Says on every window what is new there and how far something is. Home speaks for everything that has no window, so
/// that nothing is said twice.
fn mark_all(cx: &mut App) {
    let windows = windows_and_what_they_show(cx);
    let shown: Vec<SharedString> = windows.iter().filter_map(|(_, key)| key.clone()).collect();
    let doing = all_doing(cx);
    let marks = |key: &Option<SharedString>| marks(key.as_deref(), &shown, &doing, cx.try_global::<Badges>());
    let marks: Vec<_> = windows.iter().map(|(window, key)| (*window, marks(key))).collect();
    for (window, marks) in marks {
        // One that is closing has nothing to say any more.
        let _ = window.update(cx, |_, window, cx| set_taskbar_marks(marks, window, cx));
    }
}

/// `key` is what the window shows, or nothing if it is Home. `shown` are the keys of all the others.
fn marks(key: Option<&str>, shown: &[SharedString], doing: &[Doing], badges: Option<&Badges>) -> TaskbarMarks {
    let shows = |key: &str, place: &str| key.split(':').any(|part| part == place);
    let count = match (key, badges) {
        (_, None) => 0,
        (Some(key), Some(badges)) => {
            badges.all().filter(|(section, _)| *section == section_of(key)).map(|of| of.1).sum()
        }
        (None, Some(badges)) => {
            let elsewhere: HashSet<&str> = shown.iter().map(|key| section_of(key)).collect();
            badges.all().filter(|(section, _)| !elsewhere.contains(section)).map(|of| of.1).sum()
        }
    };
    let here: Vec<&Doing> = doing
        .iter()
        .filter(|doing| match key {
            Some(key) => shows(key, doing.place),
            None => !shown.iter().any(|key| shows(key, doing.place)),
        })
        .collect();
    let shares: Vec<f32> = here.iter().filter_map(|doing| doing.share).collect();
    let going = match (here.is_empty(), shares.is_empty()) {
        (true, _) => Going::Nothing,
        (false, true) => Going::Somehow,
        (false, false) => Going::Share(shares.iter().sum::<f32>() / shares.len() as f32),
    };
    TaskbarMarks { count, going }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn home_speaks_for_what_has_no_window() {
        let badges = Badges::from([("messages", 3), ("paperwork", 2)]);
        let bringing = Doing {
            id: "bring",
            name: "Bringing things along".into(),
            words: "".into(),
            share: Some(0.5),
            place: "bring",
            open: Rc::new(|_| {}),
        };
        let says = |key: Option<&str>, shown: &[&'static str]| {
            let shown: Vec<SharedString> = shown.iter().map(|key| (*key).into()).collect();
            let marks = marks(key, &shown, std::slice::from_ref(&bringing), Some(&badges));
            (marks.count, marks.going)
        };
        assert_eq!(says(None, &[]), (5, Going::Share(0.5)));
        let shown = ["messages:5c1f", "settings:bring"];
        assert_eq!(says(None, &shown), (2, Going::Nothing));
        assert_eq!(says(Some(shown[0]), &shown), (3, Going::Nothing));
        assert_eq!(says(Some(shown[1]), &shown), (0, Going::Share(0.5)));
    }
}
