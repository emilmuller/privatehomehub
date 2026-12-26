//! Each part of the app has its own place on the taskbar of Windows, and can be pinned there. Its icon says what is new
//! and how far something is, and its menu does things right away, also when the app does not run.

use std::{
    collections::{BTreeMap, HashSet},
    io,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use gpui_kit::{App, Global, Task, Window};
use hub_ui::{
    Coming, Going, Icon, IconFile, IconLook, IconPainter, Sign, TaskbarGroup, TaskbarMarks, TaskbarTask,
    icon_file_changed, keep_icon_file, set_taskbar_group, set_taskbar_marks, set_taskbar_tasks,
};

use crate::{
    Badges, all_doing,
    doing::{Doing, when_doing},
    section::when_badges,
    windows::{Seen, app_id, section_of, thing, when_shown, windows_and_what_they_show},
};

/// What the program takes to open something, before its key.
pub const OPEN: &str = "--open";
/// Only starts it, without a window.
pub const QUIET: &str = "--quiet";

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
pub(crate) fn join(key: &str, window: &mut Window, cx: &mut App) {
    if cfg!(target_os = "linux") {
        // The rest stands in the file that has this name, see `hub_setup::keep_parts`.
        return window.set_app_id(&app_id_of(Some(key)));
    }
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
    let (is_there, painter) = (path.exists(), IconPainter::of(cx));
    let keeping = cx.background_executor().spawn(async move { keep_icons(&[icon], &painter) });
    let (id, name) = (app_id_of(Some(key)), whole.title);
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
        Ok((app_id_of(key), menu.into_iter().map(task).collect::<io::Result<_>>()?))
    };
    let menus: Vec<_> = match menus.into_iter().map(menu).collect::<io::Result<_>>() {
        Ok(menus) => menus,
        Err(error) => return tracing::warn!(%error, "the icons on the taskbar have no menus"),
    };
    let painter = IconPainter::of(cx);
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

/// The id of the windows that show the thing with this key. Without one it is the app itself.
pub fn app_id_of(key: Option<&str>) -> String {
    match key {
        Some(key) => format!("{}.{}", app_id(), key.replace(':', "-")),
        None => app_id().into(),
    }
}

/// Where an icon is as a file, which is what the system wants. What is pinned leads there, so that always stays the same.
pub fn icon_path(icon: Icon) -> io::Result<PathBuf> {
    let folder = crate::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    Ok(folder.join("icons").join(format!("{}.{}", icon.name(), IconFile::HERE.ending())))
}

/// The icons whose files are right, and the style they are in. No drawing changes while the app runs.
static KEPT: Mutex<BTreeMap<&str, (Icon, IconLook)>> = Mutex::new(BTreeMap::new());

/// Paints the files of icons that are not there yet, and of those that have another drawing since an update.
pub fn keep_icons(icons: &[Icon], painter: &IconPainter) {
    let keep = |icon: Icon| -> io::Result<()> {
        // One after the other, so that nobody reads what somebody else is still writing.
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.get(icon.name()).is_some_and(|(_, look)| *look == painter.look()) {
            return Ok(());
        }
        let path = icon_path(icon)?;
        if keep_icon_file(icon, IconFile::HERE, &path, painter)? {
            icon_file_changed(&path);
        }
        kept.insert(icon.name(), (icon, painter.look()));
        Ok(())
    };
    for icon in icons {
        if let Err(error) = keep(*icon) {
            tracing::warn!(%error, icon = icon.name(), "the system has no file for an icon");
        }
    }
}

/// The style that the files of icons have.
struct FilesLook(IconLook);

impl Global for FilesLook {}

/// Paints all files again if people have chosen another style for icons.
pub(crate) fn follow_style(cx: &mut App) {
    let painter = IconPainter::of(cx);
    let before = cx.try_global::<FilesLook>().map(|look| look.0);
    if before == Some(painter.look()) {
        return;
    }
    cx.set_global(FilesLook(painter.look()));
    let painting = async move {
        let kept: Vec<Icon> =
            KEPT.lock().unwrap_or_else(PoisonError::into_inner).values().map(|(icon, _)| *icon).collect();
        keep_icons(&kept, &painter);
    };
    cx.background_executor().spawn(painting).detach();
}

/// Calls `then` when the files of icons get another style, for whoever has given them to the system.
pub fn when_icon_style(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<FilesLook>(then).detach();
}

/// Says on every window what is new there and how far something is. A chat with a window of its own speaks for itself, the
/// page of a section for the rest of it, and Home for everything that has no window, so that nothing is said twice.
fn mark_all(cx: &mut App) {
    let windows = windows_and_what_they_show(cx);
    let shown: Vec<Seen> = windows.iter().filter_map(|(_, seen)| seen.clone()).collect();
    let doing = all_doing(cx);
    let marks = |seen: &Option<Seen>| marks(seen.as_ref(), &shown, &doing, cx.try_global::<Badges>());
    let marks: Vec<_> = windows.iter().map(|(window, seen)| (*window, marks(seen))).collect();
    for (window, marks) in marks {
        // One that is closing has nothing to say any more.
        let _ = window.update(cx, |_, window, cx| set_taskbar_marks(marks, window, cx));
    }
}

/// `seen` is what the window shows, or nothing if it is Home. `shown` is what all windows show.
fn marks(seen: Option<&Seen>, shown: &[Seen], doing: &[Doing], badges: Option<&Badges>) -> TaskbarMarks {
    let shows = |seen: &Seen, place: &str| seen.key.split(':').any(|part| part == place);
    let count = badges.map_or(0, |badges| {
        // Of a section, without what stands in windows of its own.
        let rest = |(section, count): (&str, usize)| {
            let alone = shown.iter().filter(|seen| !seen.whole && section_of(&seen.key) == section);
            let alone: HashSet<&str> = alone.map(|seen| &*seen.key).collect();
            count.saturating_sub(alone.into_iter().map(|key| badges.within(key)).sum())
        };
        let has_page = |section: &str| shown.iter().any(|seen| seen.whole && section_of(&seen.key) == section);
        match seen {
            Some(seen) if !seen.whole => badges.within(&seen.key),
            Some(seen) => badges.all().filter(|(section, _)| *section == section_of(&seen.key)).map(rest).sum(),
            None => badges.all().filter(|(section, _)| !has_page(section)).map(rest).sum(),
        }
    });
    let here: Vec<&Doing> = doing
        .iter()
        .filter(|doing| match seen {
            Some(seen) => shows(seen, doing.place),
            None => !shown.iter().any(|seen| shows(seen, doing.place)),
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
        let says = |seen: Option<&Seen>, shown: &[Seen]| {
            let marks = marks(seen, shown, std::slice::from_ref(&bringing), Some(&badges));
            (marks.count, marks.going)
        };
        assert_eq!(says(None, &[]), (5, Going::Share(0.5)));
        let shown = [page("messages:5c1f"), page("settings:bring")];
        assert_eq!(says(None, &shown), (2, Going::Nothing));
        assert_eq!(says(Some(&shown[0]), &shown), (3, Going::Nothing));
        assert_eq!(says(Some(&shown[1]), &shown), (0, Going::Share(0.5)));
    }

    fn page(key: &'static str) -> Seen {
        Seen { key: key.into(), whole: true }
    }

    fn alone(key: &'static str) -> Seen {
        Seen { whole: false, ..page(key) }
    }

    #[test]
    fn a_chat_in_its_own_window_speaks_for_itself() {
        let badges = Badges::from([("mail", 4)]).with("messages", [("messages:alice", 2), ("messages:emma", 7)]);
        let count = |seen: Option<&Seen>, shown: &[Seen]| marks(seen, shown, &[], Some(&badges)).count;
        let (alice, leo, email) = (alone("messages:alice"), alone("messages:leo"), alone("mail:42"));
        assert_eq!(count(Some(&alice), &[alice.clone()]), 2);
        assert_eq!(count(None, &[alice.clone()]), 11, "Home has all others");
        // Another window of the same chat, one with nothing new, and an email.
        let all = [page("messages:emma"), alice.clone(), alice.clone(), leo, email];
        let says: Vec<_> = all.iter().map(|seen| count(Some(seen), &all)).collect();
        assert_eq!((says, count(None, &all)), (vec![7, 2, 2, 0, 0], 4));
    }
}
