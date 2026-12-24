//! Moves files so that a computer that goes off at any moment leaves something that can be sorted out.

use std::{
    fs,
    io::{self, Write},
    path::Path,
    thread,
    time::Duration,
};

/// Renames a file or folder.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
        .map_err(|error| io::Error::new(error.kind(), format!("{} could not be moved: {error}", from.display())))
}

pub fn remove(path: &Path) -> io::Result<()> {
    let removed = patiently(|| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) });
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// On Windows, a virus scanner may hold on to something for a moment.
pub fn patiently<T>(act: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..50 {
        match act() {
            Err(error) if cfg!(windows) && error.raw_os_error().is_some_and(|code| HELD.contains(&code)) => {
                thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
    act()
}

/// What Windows says about a file that somebody else has open: no access, a sharing violation, a lock violation.
const HELD: [i32; 3] = [5, 32, 33];

/// Either all of the file is there afterwards, or it is as it was before.
pub fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = fs::File::create(&new)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    rename(&new, path)?;
    sync_folder(path)
}

/// Makes sure that a rename survives a power cut. Windows does that by itself and has no way to ask for it.
pub fn sync_folder(of: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(folder) = of.parent() {
        fs::File::open(folder)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = of;
    Ok(())
}

/// What is in a folder. Nothing if it is not there.
pub fn names(folder: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        entries => entries?.map(|entry| Ok(entry?.file_name())).collect(),
    }
}
