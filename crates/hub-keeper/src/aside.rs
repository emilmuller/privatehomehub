use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use crate::files::{names, patiently, remove, rename, sync_folder};

/// Where the copy is, in the folder it is a copy of.
const COPY: &str = "before-update";

/// So many files are copied at the same time. A database has thousands of small ones, and Windows takes a moment to
/// write out each. The hub is offline meanwhile.
const AT_ONCE: usize = 8;

/// A copy of somebody's data from right before an update.
///
/// It is an ordinary copy of files, made while nothing uses them. That needs no knowledge of what is in them, so it
/// also holds for whatever a later version keeps there.
pub struct Aside {
    data: PathBuf,
    /// What does not change with a version, or can be made again. Everything else is copied, so that nobody has to
    /// remember to add something here. A path with a folder, such as `postgres/programs`, leaves out a part of it.
    left_out: Vec<PathBuf>,
}

impl Aside {
    pub fn new(data: &Path, left_out: impl IntoIterator<Item: Into<PathBuf>>) -> Self {
        Self { data: data.to_owned(), left_out: left_out.into_iter().map(Into::into).collect() }
    }

    fn folder(&self) -> PathBuf {
        self.data.join(COPY)
    }

    /// What was moved out of the way of the copy.
    fn failed(&self) -> PathBuf {
        self.folder().join("failed")
    }

    fn copy(&self) -> PathBuf {
        self.folder().join("copy")
    }

    /// Only there when it is complete.
    pub fn exists(&self) -> bool {
        self.copy().is_dir()
    }

    /// How many bytes a copy takes.
    pub fn size(&self) -> io::Result<u64> {
        self.items()?.iter().map(|item| size(&self.data.join(item))).sum()
    }

    /// Either there is a complete copy afterwards, or nothing of it.
    pub fn make(&self) -> io::Result<()> {
        self.forget()?;
        self.make_anew().inspect_err(|_| _ = self.forget())
    }

    fn make_anew(&self) -> io::Result<()> {
        let partial = self.folder().join("partial");
        fs::create_dir_all(&partial)?;
        #[cfg(unix)]
        fs::set_permissions(self.folder(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let mut plan = Plan::default();
        for item in self.items()? {
            let to = partial.join(&item);
            if let Some(folder) = to.parent() {
                fs::create_dir_all(folder)?;
            }
            plan.add(&self.data.join(&item), &to)?;
        }
        plan.copy()?;
        write_out(&partial)?;
        rename(&partial, &self.copy())?;
        sync_folder(&self.copy())
    }

    /// Puts everything back as it was. Can be interrupted at any point and called again.
    pub fn bring_back(&self) -> io::Result<()> {
        if !self.exists() {
            return Ok(());
        }
        let failed = self.failed();
        // There as soon as everything of the version that did not work is out of the way. What is in `data` from then on
        // comes from the copy.
        let cleared = self.folder().join("cleared");
        if !cleared.exists() {
            for item in self.items()? {
                let to = failed.join(&item);
                fs::create_dir_all(to.parent().unwrap_or(&failed))?;
                rename(&self.data.join(&item), &to)?;
            }
            crate::files::write(&cleared, b"")?;
        }
        let copy = self.copy();
        for item in items_in(&copy, &self.left_out)? {
            let to = self.data.join(&item);
            fs::create_dir_all(to.parent().unwrap_or(&self.data))?;
            rename(&copy.join(&item), &to)?;
        }
        sync_folder(&self.copy())?;
        self.forget()
    }

    /// Takes the copy away.
    pub fn forget(&self) -> io::Result<()> {
        // The copy goes first: without it, nothing is brought back.
        let going = self.folder().join("going");
        if self.exists() {
            remove(&going)?;
            rename(&self.copy(), &going)?;
        }
        remove(&self.folder())
    }

    fn items(&self) -> io::Result<Vec<PathBuf>> {
        items_in(&self.data, &self.left_out)
    }
}

/// Everything in a folder, in pieces that are as large as possible.
fn items_in(folder: &Path, left_out: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut items = Vec::new();
    for name in names(folder)? {
        let name = PathBuf::from(name);
        let inside: Vec<&Path> = left_out.iter().filter_map(|path| path.strip_prefix(&name).ok()).collect();
        if name == Path::new(COPY) || inside.iter().any(|rest| rest.as_os_str().is_empty()) {
            continue;
        }
        if inside.is_empty() {
            items.push(name);
            continue;
        }
        let parts = names(&folder.join(&name))?.into_iter().map(PathBuf::from);
        items.extend(parts.filter(|part| !inside.contains(&part.as_path())).map(|part| name.join(part)));
    }
    Ok(items)
}

fn size(path: &Path) -> io::Result<u64> {
    let about = fs::symlink_metadata(path)?;
    if !about.is_dir() {
        return Ok(about.len());
    }
    names(path)?.iter().map(|name| size(&path.join(name))).sum()
}

/// What to copy. The folders are there already.
#[derive(Default)]
struct Plan {
    files: Vec<(PathBuf, PathBuf)>,
    folders: Vec<(PathBuf, fs::Permissions)>,
}

impl Plan {
    fn add(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let about = fs::symlink_metadata(from)?;
        if about.is_dir() {
            fs::create_dir(to)?;
            for name in names(from)? {
                self.add(&from.join(&name), &to.join(&name))?;
            }
            self.folders.push((to.to_owned(), about.permissions()));
        } else if about.is_file() {
            self.files.push((from.to_owned(), to.to_owned()));
        }
        // Everything else is a socket, which means nothing while nobody listens.
        Ok(())
    }

    fn copy(self) -> io::Result<()> {
        let next = AtomicUsize::new(0);
        let work = || {
            while let Some((from, to)) = self.files.get(next.fetch_add(1, Ordering::Relaxed)) {
                // Nobody has to go on if one is missing.
                copy_file(from, to).inspect_err(|_| next.store(self.files.len(), Ordering::Relaxed))?;
            }
            Ok(())
        };
        thread::scope(|scope| {
            let threads: Vec<_> = (0..AT_ONCE).map(|_| scope.spawn(work)).collect();
            threads.into_iter().try_for_each(|thread| thread.join().unwrap_or_else(|_| Err(io::Error::other("panic"))))
        })?;
        // PostgreSQL refuses a folder that others can read. Last, because some may allow no changes.
        self.folders.into_iter().try_for_each(|(folder, permissions)| fs::set_permissions(folder, permissions))
    }
}

fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    // Takes no room and no time where the file system can share what is the same.
    patiently(|| fs::copy(from, to))
        .map_err(|error| io::Error::new(error.kind(), format!("couldn't copy {}: {error}", from.display())))?;
    // There is no other way on Windows, and only for a file that is open for writing.
    if cfg!(windows) && !fs::symlink_metadata(to)?.permissions().readonly() {
        fs::File::options().write(true).open(to)?.sync_all()?;
    }
    Ok(())
}

/// Waits until the disk has all of it. At once, because a database is thousands of files.
fn write_out(folder: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    rustix::fs::syncfs(fs::File::open(folder)?)?;
    #[cfg(all(unix, not(target_os = "linux")))]
    rustix::fs::sync();
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT_OUT: &[&str] = &["files", "postgres/programs"];

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn data() -> tempfile::TempDir {
        let data = tempfile::tempdir().unwrap();
        for (file, text) in [
            ("secrets/identity", "me"),
            ("postgres/data/table", "old"),
            ("postgres/programs/pg", "program"),
            ("files/photo", "photo"),
            ("settings.json", "old"),
        ] {
            write(data.path().join(file), text);
        }
        data
    }

    fn read(data: &Path, file: &str) -> Option<String> {
        fs::read_to_string(data.join(file)).ok()
    }

    /// What a new version may do before it fails.
    fn change(data: &Path) {
        write(data.join("postgres/data/table"), "new");
        write(data.join("settings.json"), "new");
        write(data.join("index/words"), "made by the new version");
        write(data.join("files/other"), "stays");
        fs::remove_file(data.join("secrets/identity")).unwrap();
    }

    fn check(data: &Path) {
        assert_eq!(read(data, "postgres/data/table").as_deref(), Some("old"));
        assert_eq!(read(data, "settings.json").as_deref(), Some("old"));
        assert_eq!(read(data, "secrets/identity").as_deref(), Some("me"));
        assert_eq!(read(data, "postgres/programs/pg").as_deref(), Some("program"));
        assert_eq!(read(data, "files/other").as_deref(), Some("stays"));
        assert!(!data.join("index").exists());
        assert!(!data.join(COPY).exists());
    }

    #[test]
    fn everything_comes_back() {
        let data = data();
        let aside = Aside::new(data.path(), LEFT_OUT);
        assert_eq!(aside.size().unwrap(), 8);
        aside.make().unwrap();
        assert!(!data.path().join(COPY).join("copy/files").exists());
        change(data.path());
        aside.bring_back().unwrap();
        check(data.path());
        // Without a copy there is nothing to do.
        aside.bring_back().unwrap();
        check(data.path());
    }

    #[test]
    fn a_power_cut_at_any_moment_does_no_harm() {
        let before = data();
        let aside = Aside::new(before.path(), LEFT_OUT);
        aside.make().unwrap();
        change(before.path());
        // Does by hand what `bring_back` does, up to a certain step.
        for steps in 0..8 {
            let data = tempfile::tempdir().unwrap();
            let folder = data.path().join("home");
            let mut plan = Plan::default();
            plan.add(before.path(), &folder).unwrap();
            plan.copy().unwrap();
            let aside = Aside::new(&folder, LEFT_OUT);
            let mut left = steps;
            for item in aside.items().unwrap() {
                if left > 0 {
                    left -= 1;
                    fs::create_dir_all(aside.failed().join(&item).parent().unwrap()).unwrap();
                    fs::rename(folder.join(&item), aside.failed().join(&item)).unwrap();
                }
            }
            if left > 0 {
                fs::write(folder.join(COPY).join("cleared"), "").unwrap();
                for item in items_in(&aside.copy(), &aside.left_out).unwrap().iter().take(left) {
                    fs::create_dir_all(folder.join(item).parent().unwrap()).unwrap();
                    fs::rename(aside.copy().join(item), folder.join(item)).unwrap();
                }
            }
            aside.bring_back().unwrap();
            check(&folder);
        }
    }
}
