//! Tells Explorer what is new. It hears by itself of most of what happens on a disk, but not of everything that is done
//! to files of the cloud, and then its windows go on showing what was there before.

use std::path::Path;

use windows::{
    Win32::UI::Shell::{
        SHCNE_CREATE, SHCNE_DELETE, SHCNE_ID, SHCNE_MKDIR, SHCNE_RENAMEFOLDER, SHCNE_RENAMEITEM, SHCNE_RMDIR,
        SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify,
    },
    core::HSTRING,
};

#[derive(Debug, Clone, Copy)]
pub enum Told {
    NewFile,
    NewFolder,
    NoFile,
    NoFolder,
    /// Another content, or another sign beside it.
    Changed,
    /// Much in this folder.
    ChangedInside,
}

/// The path has to be one that people know, without `\\?\` in front.
pub fn tell(what: Told, path: &Path) {
    let what = match what {
        Told::NewFile => SHCNE_CREATE,
        Told::NewFolder => SHCNE_MKDIR,
        Told::NoFile => SHCNE_DELETE,
        Told::NoFolder => SHCNE_RMDIR,
        Told::Changed => SHCNE_UPDATEITEM,
        Told::ChangedInside => SHCNE_UPDATEDIR,
    };
    notify(what, path, None);
}

pub fn tell_new_name(from: &Path, to: &Path, is_dir: bool) {
    notify(if is_dir { SHCNE_RENAMEFOLDER } else { SHCNE_RENAMEITEM }, from, Some(to));
}

fn notify(what: SHCNE_ID, path: &Path, to: Option<&Path>) {
    let path = HSTRING::from(path.as_os_str());
    let to = to.map(|to| HSTRING::from(to.as_os_str()));
    // SAFETY: Both are texts that end with a zero, and Explorer has its own copy of them when this returns.
    #[allow(unsafe_code)]
    unsafe {
        SHChangeNotify(what, SHCNF_PATHW, Some(path.as_ptr().cast()), to.as_ref().map(|to| to.as_ptr().cast()));
    }
}
