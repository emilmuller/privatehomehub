//! How the taskbar of Windows treats our windows: like those of several programs, one for each part of the app.

use std::path::Path;

use gpui_kit::Window;

/// Windows that stand together on the taskbar. Pinned there, they start again from there.
pub struct TaskbarGroup<'a> {
    /// Up to 128 letters, without spaces.
    pub id: &'a str,
    pub name: &'a str,
    /// What opens it, with the path of the program.
    pub command: &'a str,
    /// An `.ico` file.
    pub icon: &'a Path,
}

#[cfg(target_os = "windows")]
pub fn set_taskbar_group(group: &TaskbarGroup, window: &Window) {
    use windows::{
        Win32::{
            Storage::EnhancedStorage::{
                PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource,
                PKEY_AppUserModel_RelaunchIconResource,
            },
            System::Com::StructuredStorage::PROPVARIANT,
            UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
        },
        core::Result,
    };

    let Some(handle) = crate::window::native(window) else { return };
    let icon = format!("{},0", group.icon.display());
    let set = || -> Result<()> {
        // SAFETY: the window is open for as long as it is borrowed.
        #[allow(unsafe_code)]
        let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(handle)? };
        // Windows looks at the others when the id changes, so that comes last.
        for (key, value) in [
            (PKEY_AppUserModel_RelaunchCommand, group.command),
            (PKEY_AppUserModel_RelaunchDisplayNameResource, group.name),
            (PKEY_AppUserModel_RelaunchIconResource, &icon),
            (PKEY_AppUserModel_ID, group.id),
        ] {
            // SAFETY: Windows copies both during the call.
            #[allow(unsafe_code)]
            unsafe {
                store.SetValue(&raw const key, &PROPVARIANT::from(value))?;
            }
        }
        Ok(())
    };
    if let Err(error) = set() {
        tracing::warn!(%error, "a window stays with the others on the taskbar");
    }
}

#[cfg(not(target_os = "windows"))]
pub fn set_taskbar_group(_: &TaskbarGroup, _: &Window) {}
