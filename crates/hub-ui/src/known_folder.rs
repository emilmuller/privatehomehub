//! Folders that people can move, so that only Windows knows where they are.

use std::path::PathBuf;

/// Where Windows puts screenshots, which is often in OneDrive. It may not be there before the first one.
pub fn screenshots_folder() -> Option<PathBuf> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Screenshots, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
    };
    // SAFETY: Windows gives us the text, and it is freed once it was copied.
    #[allow(unsafe_code)]
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_DONT_VERIFY, None);
        let path = path.inspect_err(|error| tracing::warn!(%error, "nobody knows where screenshots go")).ok()?;
        let copied = path.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(path.0.cast()));
        copied
    }
}
