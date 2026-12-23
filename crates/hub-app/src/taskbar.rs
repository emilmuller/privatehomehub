//! Each part of the app has its own place on the taskbar of Windows, can be pinned there, and starts again from there.

use std::{fs, io};

use gpui_kit::{App, Window};
use hub_ui::{TaskbarGroup, icon_file, set_taskbar_group};

use crate::windows::{APP_ID, Sign, thing};

/// What the program takes to open something, before its key.
pub const OPEN: &str = "--open";

/// Puts a window with the others that show the thing with this key, or something in it.
pub(crate) fn join(key: &str, window: &Window, cx: &mut App) {
    if !cfg!(target_os = "windows") {
        return;
    }
    let Some(whole) = thing(key, cx) else { return };
    let Sign::Icon(icon) = whole.sign else { return };
    let name = key.replace(':', "-");
    let ready = || -> io::Result<()> {
        let folder = crate::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        let folder = folder.join("icons");
        let path = folder.join(format!("{name}.ico"));
        let picture = icon_file(icon, cx).ok_or_else(|| io::Error::other("the icon cannot be painted"))?;
        if fs::read(&path).ok().as_ref() != Some(&picture) {
            fs::create_dir_all(&folder)?;
            fs::write(&path, picture)?;
        }
        let command = format!("\"{}\" {OPEN} {key}", std::env::current_exe()?.display());
        let id = format!("{APP_ID}.{name}");
        set_taskbar_group(&TaskbarGroup { id: &id, name: &whole.title, command: &command, icon: &path }, window);
        Ok(())
    };
    if let Err(error) = ready() {
        tracing::warn!(%error, "a window has no place of its own on the taskbar");
    }
}
