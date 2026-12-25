//! Each part of the app has its own place on the taskbar of Windows, and can be pinned there. Its icon says what is new
//! and how far something is, and its menu does things right away, also when the app does not run.

use std::{
    collections::{BTreeSet, HashSet},
    io,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use gpui_kit::{App, Global, SharedString, SvgRenderer, Task, Window};
use hub_ui::{
    Coming, Going, Icon, Sign, TaskbarGroup, TaskbarMarks, TaskbarTask, icon_file_changed, keep_icon_file,
    set_taskbar_group, set_taskbar_marks, set_taskbar_tasks,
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

/// The menus as they were filled last, by the id of their group.
#[derive(Default)]
struct Menus {
    known: Vec<(String, Vec<TaskbarTask>)>,
    filling: Option<Task<()>>,
}

impl Global for Menus {}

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
    let (path, command) = match (icon_path(icon), std::env::current_exe()) {
        (Ok(path), Ok(program)) => (path, format!("\"{}\" {OPEN} {key}", program.display())),
        (Err(error), _) | (_, Err(error)) => {
            return tracing::warn!(%error, "a window has no place of its own on the taskbar");
        }
    };
    let (is_there, painter) = (path.exists(), cx.svg_renderer());
    let keeping = cx.background_executor().spawn(async move { keep_icons(&[icon], &painter) });
    let (id, name) = (group(Some(key)), whole.title);
    let give = move |window: &Window| {
        set_taskbar_group(&TaskbarGroup { id: &id, name: &name, command: &command, icon: &path }, window);
    };
    if is_there {
        give(window);
        return keeping.detach();
    }
    // Windows looks at the file right away. That is so only once, because it stays, and the window waits for it.
    let coming = Coming::new(cx);
    let giving = window.spawn(cx, async move |cx| {
        keeping.await;
        let _ = cx.update(|window, _| give(window));
        drop(coming);
    });
    giving.detach();
}

/// Fills the menus on the taskbar: those of the things with these keys, and the one of the app itself, which has none.
pub fn fill_taskbar_menus(menus: Vec<(Option<&'static str>, Vec<Quick>)>, cx: &mut App) {
    if !cfg!(target_os = "windows") {
        return;
    }
    let icons: Vec<Icon> = menus.iter().flat_map(|(_, menu)| menu).map(|quick| quick.icon).collect();
    let task = |quick: Quick| -> io::Result<_> {
        Ok(TaskbarTask { icon: icon_path(quick.icon)?, name: quick.name, arguments: quick.ask })
    };
    let menu = |(key, menu): (Option<&str>, Vec<Quick>)| -> io::Result<_> {
        Ok((group(key), menu.into_iter().map(task).collect::<io::Result<_>>()?))
    };
    let menus: Vec<_> = match menus.into_iter().map(menu).collect::<io::Result<_>>() {
        Ok(menus) => menus,
        Err(error) => return tracing::warn!(%error, "the icons on the taskbar have no menus"),
    };
    let painter = cx.svg_renderer();
    let last = cx.default_global::<Menus>();
    if last.known == menus {
        return;
    }
    last.known.clone_from(&menus);
    let before = last.filling.take();
    let filling = cx.background_executor().spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        keep_icons(&icons, &painter);
        set_taskbar_tasks(menus);
    });
    cx.global_mut::<Menus>().filling = Some(filling);
}

/// The id of the windows that show the thing with this key.
fn group(key: Option<&str>) -> String {
    match key {
        Some(key) => format!("{}.{}", app_id(), key.replace(':', "-")),
        None => app_id().into(),
    }
}

/// Where an icon is as a file, which is what Windows wants. What is pinned leads there, so that always stays the same.
fn icon_path(icon: Icon) -> io::Result<PathBuf> {
    let folder = crate::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    Ok(folder.join("icons").join(format!("{}.ico", icon.name())))
}

/// Paints the files of icons that are not there yet, and of those that have another drawing since an update.
fn keep_icons(icons: &[Icon], painter: &SvgRenderer) {
    /// Those that are right. No drawing changes while the app runs.
    static KEPT: Mutex<BTreeSet<&str>> = Mutex::new(BTreeSet::new());

    let keep = |icon: Icon| -> io::Result<()> {
        // One after the other, so that nobody reads what somebody else is still writing.
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.contains(icon.name()) {
            return Ok(());
        }
        let path = icon_path(icon)?;
        if keep_icon_file(icon, &path, painter)? {
            icon_file_changed(&path);
        }
        kept.insert(icon.name());
        Ok(())
    };
    for icon in icons {
        if let Err(error) = keep(*icon) {
            tracing::warn!(%error, icon = icon.name(), "the taskbar has no file for an icon");
        }
    }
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
        let badges = Badges::from([("messages", 3), ("mail", 2)]);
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
