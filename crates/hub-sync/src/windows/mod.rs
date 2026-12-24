//! The folder in Windows Explorer, by the way that OneDrive uses too: the Cloud Files API. Every file is there with its
//! name, size and date from the start, and Windows asks for the content the moment somebody opens it.
//!
//! What something is stands in the file system, next to the file: Windows keeps a few bytes for us with each one. So it
//! stays known however often it is renamed or moved.

mod answers;
mod previews;
mod root;
mod scan;
mod tell;

use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io,
    mem::{ManuallyDrop, offset_of},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use cloud_filter::{
    ext::FileExt,
    metadata::Metadata,
    placeholder::{ConvertOptions, PinOptions, PinState, Placeholder, PlaceholderInfo, UpdateOptions},
    placeholder_create_info::{BatchCreate, PlaceholderCreateInfo},
    utility::FileTime,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_UNPINNED,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
        FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA, FileDispositionInfoEx,
        FileRenameInfo, SetFileInformationByHandle, WRITE_DAC,
    },
};

use crate::{
    disk::{Disk, Entry, Facts, Rel, Version, changed, join, moved},
    place::{Tag, is_litter},
};

use self::tell::{Told, tell, tell_new_name};

pub use root::Explorer;

/// What Windows is asked to do with the content of a file, by the menu in Explorer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    /// "Always keep on this device"
    Keep,
    /// "Free up space"
    Free,
}

/// By folder, with the name and the key.
type Wishes = HashMap<String, Vec<(String, u64, Wish)>>;

pub struct WindowsDisk {
    /// With `\\?\` in front, so that paths can be longer than 260 letters.
    root: PathBuf,
    /// The way Explorer knows it.
    called: PathBuf,
    /// What is known about files that have not changed since, by key. Opening each one takes a while.
    known: Mutex<HashMap<u64, (i64, Entry)>>,
    wishes: Mutex<Wishes>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// So that the kind of an error can be asked for. Windows wraps its error codes into others.
fn plain(error: windows::core::Error) -> io::Error {
    let code = error.code().0 as u32;
    if code >> 16 == 0x8007 { io::Error::from_raw_os_error((code & 0xFFFF) as i32) } else { io::Error::other(error) }
}

fn below(root: &Path, path: &Rel) -> PathBuf {
    let mut all = root.to_path_buf();
    all.extend(path.split('/').filter(|name| !name.is_empty()));
    all
}

fn time(time: SystemTime) -> FileTime {
    // Windows counts from 1601, and a photo may have any date.
    FileTime::try_from(time).ok().filter(|time| *time > FileTime::UNIX_EPOCH).unwrap_or(FileTime::UNIX_EPOCH)
}

/// What Windows keeps for us with a file: what it is, and how long its content is on the hub.
struct Label {
    tag: Tag,
    size: u64,
}

impl Label {
    fn read(bytes: &[u8]) -> Option<Self> {
        let (tag, size) = str::from_utf8(bytes).ok()?.rsplit_once(' ')?;
        Some(Self { tag: tag.parse().ok()?, size: size.parse().ok()? })
    }

    fn of(info: Option<&PlaceholderInfo>) -> Option<Self> {
        Self::read(info?.blob())
    }

    fn write(&self) -> Vec<u8> {
        format!("{} {}", self.tag, self.size).into_bytes()
    }
}

/// Whether a file still has the content that the hub had. Windows forgets that it is in sync when it gets another name.
/// If something is missing in it and nobody wrote to the rest, that is all that happened. Of a file that is here as a
/// whole nobody knows without reading it.
fn is_as_it_came(info: Option<&PlaceholderInfo>, size: u64) -> bool {
    let (Some(info), Some(label)) = (info, Label::of(info)) else { return false };
    let is_missing_some = u64::try_from(info.on_disk_data_size()).is_ok_and(|here| here < size);
    info.is_in_sync() || (is_missing_some && info.modified_data_size() == 0 && label.size == size)
}

/// Uses what belongs to somebody else as a file for a moment.
fn as_file<T>(placeholder: &Placeholder, work: impl FnOnce(&File) -> io::Result<T>) -> io::Result<T> {
    let handle = placeholder.win32_handle().map_err(plain)?;
    // SAFETY: The handle is open for as long as `handle` lives, and is not closed here.
    #[allow(unsafe_code)]
    let file = ManuallyDrop::new(unsafe { File::from_raw_handle(handle.as_raw_handle()) });
    work(&file)
}

/// Fails if another one is at that path by now than the one that was meant.
fn is_this(file: &File, key: u64) -> io::Result<()> {
    if scan::facts(file)?.key == key { Ok(()) } else { Err(moved()) }
}

/// To move or remove it. From here on it is this one, whatever is at the path by then.
fn grab(path: &Path, key: u64, share: FILE_SHARE_MODE) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0).share_mode(share.0);
    options.custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0);
    let file = options.open(path)?;
    is_this(&file, key)?;
    Ok(file)
}

/// Fails if there is something already.
fn rename_to(file: &File, to: &Path) -> io::Result<()> {
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    let length = size_of_val(name.as_slice());
    let size = size_of::<FILE_RENAME_INFO>().max(offset_of!(FILE_RENAME_INFO, FileName) + length + size_of::<u16>());
    // Eight bytes each, because it has to begin at such a place. All zeros also means that nothing is replaced.
    let mut buffer = vec![0u64; size.div_ceil(size_of::<u64>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: The buffer has room for the name and the zero after it, and the handle is open.
    #[allow(unsafe_code)]
    unsafe {
        (*info).FileNameLength = length as u32;
        (&raw mut (*info).FileName).cast::<u16>().copy_from_nonoverlapping(name.as_ptr(), name.len());
        SetFileInformationByHandle(HANDLE(file.as_raw_handle()), FileRenameInfo, info.cast(), size as u32)
    }
    .map_err(plain)
}

/// Fails for a folder with something in it.
fn remove(file: File) -> io::Result<()> {
    let how = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    // SAFETY: The handle is open, and the size is the one of what is handed over.
    #[allow(unsafe_code)]
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            (&raw const how).cast(),
            size_of_val(&how) as u32,
        )
    }
    .map_err(plain)
}

fn version_of(file: &File) -> io::Result<Version> {
    let facts = scan::facts(file)?;
    // Every change has a number of its own on NTFS. Where there are none, the time has to do.
    let change = file.usn().ok().filter(|usn| *usn != 0).unwrap_or(facts.changed);
    Ok(Version { key: facts.key, change })
}

impl WindowsDisk {
    pub fn new(root: &Path) -> io::Result<Self> {
        // Gives it the prefix, too.
        let path = fs::canonicalize(root)?;
        Ok(Self { root: path, called: root.into(), known: Mutex::default(), wishes: Mutex::default() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn at(&self, path: &Rel) -> PathBuf {
        below(&self.root, path)
    }

    /// Windows that show it should show that something about it is different.
    fn tell(&self, what: Told, path: &Rel) {
        tell(what, &below(&self.called, path));
    }

    /// Only to look at what Windows knows about it. Neither fetches anything nor is in the way of anybody.
    fn peek(path: &Path) -> io::Result<Placeholder> {
        let mut options = OpenOptions::new();
        options.access_mode(FILE_READ_ATTRIBUTES.0);
        options.custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0);
        Ok(options.open(path)?.into())
    }

    /// To change what Windows knows about it. Nobody else can write to a file in the meantime.
    fn hold(&self, path: &Path, key: u64) -> io::Result<Placeholder> {
        let is_dir = fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let held = if is_dir {
            Placeholder::options().write_access().open(path).map_err(plain)?
        } else {
            // Whoever may read a file makes Windows fetch all of it, even without reading anything.
            let open = |access: u32| {
                let mut options = OpenOptions::new();
                options.access_mode(FILE_READ_ATTRIBUTES.0 | access);
                options.share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0);
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
                options.open(path)
            };
            let held = match open(FILE_WRITE_DATA.0) {
                // A camera may protect a photo from being written to. This is enough to say what it is, and as nobody
                // may write to it, it stays the same meanwhile.
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => open(WRITE_DAC.0 | DELETE.0),
                held => held,
            };
            held?.into()
        };
        as_file(&held, |file| is_this(file, key))?;
        lock(&self.known).remove(&key);
        Ok(held)
    }

    fn look(&self, at: &Rel, folder: &Path, seen: &scan::Seen) -> io::Result<Entry> {
        if let Some((changed, entry)) = lock(&self.known).get(&seen.key)
            && *changed == seen.changed
        {
            return Ok(Entry { name: seen.name.clone(), whole: seen.is_whole(), ..entry.clone() });
        }
        let is_dir = seen.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let path = folder.join(&seen.name);
        let info = Self::peek(&path)?.info().map_err(plain)?;
        let tag = Label::of(info.as_ref()).map(|label| label.tag);
        let in_sync = info.as_ref().is_some_and(PlaceholderInfo::is_in_sync);
        let changed = !is_dir && !is_as_it_came(info.as_ref(), seen.size);
        if is_dir && tag.is_some() && !in_sync {
            // Windows forgets it when something in a folder changes, and then Explorer says that it waits for us.
            let held = Placeholder::options().write_access().open(&path);
            match held.and_then(|mut held| held.mark_in_sync(true, None).map(drop)) {
                Ok(()) => self.tell(Told::Changed, &join(at, &seen.name)),
                Err(error) => tracing::debug!(%error, "a folder looks as if it waits"),
            }
        } else if !is_dir && !in_sync && !changed {
            // While somebody has it open it waits a little longer.
            match self.settle(&path, seen.key) {
                Ok(()) => self.tell(Told::Changed, &join(at, &seen.name)),
                Err(error) => tracing::debug!(%error, "a file looks as if it waits"),
            }
        }
        let entry = Entry {
            name: seen.name.clone(),
            is_dir,
            key: seen.key,
            tag,
            changed,
            whole: seen.is_whole(),
            size: seen.size,
            modified: seen.modified,
        };
        lock(&self.known).insert(seen.key, (seen.changed, entry.clone()));
        Ok(entry)
    }

    /// Says that a file with a new name is in sync, if it is.
    fn settle(&self, path: &Path, key: u64) -> io::Result<()> {
        let mut held = self.hold(path, key)?;
        let size = as_file(&held, |file| Ok(file.metadata()?.len()))?;
        if is_as_it_came(held.info().map_err(plain)?.as_ref(), size) {
            held.mark_in_sync(true, None).map_err(plain)?;
        }
        Ok(())
    }

    /// Whether something in this folder would be lost if Windows let go of everything that is not here as a whole: a
    /// file of which only a part was fetched, and somebody wrote to that. Tries to fetch the rest first.
    fn make_whole(&self, folder: &Rel) -> io::Result<()> {
        for entry in self.list(folder)? {
            let at = join(folder, &entry.name);
            if entry.is_dir {
                self.make_whole(&at)?;
            } else if entry.changed && !entry.whole {
                Self::hydrate(&self.at(&at), entry.key)?;
            }
        }
        Ok(())
    }

    fn free(&self, path: &Path, key: u64) -> io::Result<()> {
        let held = self.hold(path, key)?;
        if !held.info().map_err(plain)?.is_some_and(|info| info.is_in_sync()) {
            return Err(changed());
        }
        as_file(&held, |file| file.dehydrate(..).map_err(plain))
    }

    fn hydrate(path: &Path, key: u64) -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        let file = options.open(path)?;
        is_this(&file, key)?;
        Placeholder::from(file).hydrate(..).map_err(plain)
    }
}

impl Disk for WindowsDisk {
    fn key(&self) -> io::Result<u64> {
        let mut options = OpenOptions::new();
        options.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0);
        Ok(scan::facts(&options.open(&self.root)?)?.key)
    }

    fn find(&self, key: u64) -> io::Result<Option<String>> {
        let Some(path) = scan::find(&self.root, key)? else { return Ok(None) };
        Ok(path.strip_prefix(&self.root).ok().map(|path| path.to_string_lossy().replace('\\', "/")))
    }

    fn list(&self, folder: &Rel) -> io::Result<Vec<Entry>> {
        let path = self.at(folder);
        let mut entries = Vec::new();
        let mut wishes = Vec::new();
        for seen in scan::folder(&path)? {
            let attributes = seen.attributes;
            let is_link = attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && scan::is_link(seen.reparse);
            if is_link {
                // It leads to somewhere else, and what is there is not ours.
                continue;
            }
            let entry = match self.look(folder, &path, &seen) {
                Ok(entry) => entry,
                // Gone since. Whoever took it away will be heard of.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if !entry.is_dir && entry.tag.is_some() {
                if attributes & FILE_ATTRIBUTE_PINNED.0 != 0 && !entry.whole {
                    wishes.push((entry.name.clone(), entry.key, Wish::Keep));
                } else if attributes & FILE_ATTRIBUTE_UNPINNED.0 != 0 && entry.whole && !entry.changed && entry.size > 0
                {
                    wishes.push((entry.name.clone(), entry.key, Wish::Free));
                }
            }
            entries.push(entry);
        }
        lock(&self.wishes).insert(folder.into(), wishes);
        Ok(entries)
    }

    fn make_folder(&self, at: &Rel, tag: &Tag) -> io::Result<()> {
        let path = self.at(at);
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let now = time(SystemTime::now());
        let new = PlaceholderCreateInfo::new(name)
            .metadata(Metadata::directory().created(now).written(now).changed(now).accessed(now))
            .has_no_children()
            .mark_in_sync()
            .blob(Label { tag: *tag, size: 0 }.write());
        new.create(folder).map_err(plain)?;
        self.tell(Told::NewFolder, at);
        Ok(())
    }

    fn make_files(&self, folder: &Rel, files: &[(String, Tag, Facts)]) -> Vec<io::Result<()>> {
        let new = |(name, tag, facts): &(String, Tag, Facts)| {
            let then = time(facts.modified);
            PlaceholderCreateInfo::new(OsStr::new(name))
                .metadata(Metadata::file().size(facts.size).created(then).written(then).changed(then).accessed(then))
                .mark_in_sync()
                .blob(Label { tag: *tag, size: facts.size }.write())
        };
        let mut new: Vec<_> = files.iter().map(new).collect();
        // Each one says for itself whether it worked.
        let _ = new.create(self.at(folder));
        // One by one it would take Explorer long, and all at once it reads the folder again.
        if files.len() > 50 {
            self.tell(Told::ChangedInside, folder);
        } else {
            for (name, ..) in files {
                self.tell(Told::NewFile, &join(folder, name));
            }
        }
        new.iter().map(|new| new.result().map(drop).map_err(plain)).collect()
    }

    fn renew(&self, at: &Rel, key: u64, tag: &Tag, facts: Facts) -> io::Result<()> {
        let mut held = self.hold(&self.at(at), key)?;
        let info = held.info().map_err(plain)?;
        let size = as_file(&held, |file| Ok(file.metadata()?.len()))?;
        if !is_as_it_came(info.as_ref(), size) {
            return Err(changed());
        }
        if !info.as_ref().is_some_and(PlaceholderInfo::is_in_sync) {
            held.mark_in_sync(true, None).map_err(plain)?;
        }
        // Windows does not let go of what somebody wants to keep. So for a moment nobody does, and then it is fetched
        // again.
        let kept = info.is_some_and(|info| info.pin_state() == PinState::Pinned);
        if kept {
            held.mark_pin(PinState::Unspecified, PinOptions::default()).map_err(plain)?;
        }
        let then = time(facts.modified);
        let blob = Label { tag: *tag, size: facts.size }.write();
        let new = UpdateOptions::default()
            .metadata(Metadata::file().size(facts.size).written(then).changed(then))
            .blob(&blob)
            .update_if_in_sync()
            .mark_in_sync();
        // An empty file has nothing to let go of.
        let new = if facts.size > 0 { new.dehydrate() } else { new };
        let done = held.update(new, None).map(drop).map_err(plain);
        if kept {
            held.mark_pin(PinState::Pinned, PinOptions::default()).map_err(plain)?;
        }
        drop(held);
        self.tell(Told::Changed, at);
        done
    }

    fn put_tag(&self, at: &Rel, key: u64, tag: &Tag, same_as: Option<Version>) -> io::Result<()> {
        let mut held = self.hold(&self.at(at), key)?;
        let is_dir = as_file(&held, |file| Ok(file.metadata()?.is_dir()))?;
        let same = match same_as {
            Some(version) => Some(as_file(&held, version_of)? == version),
            None => is_dir.then_some(true),
        };
        let info = held.info().map_err(plain)?;
        let size = as_file(&held, |file| Ok(file.metadata()?.len()))?;
        // How long the content of the hub is only stays known if it is the same one.
        let before = Label::of(info.as_ref()).filter(|label| label.tag.content == tag.content).map(|label| label.size);
        let size = if same == Some(true) { size } else { before.unwrap_or(u64::MAX) };
        let blob = Label { tag: *tag, size }.write();
        if info.is_none() {
            let new = ConvertOptions::default().blob(blob);
            let new = if same == Some(true) { new.mark_in_sync() } else { new };
            held.convert_to_placeholder(new, None).map_err(plain)?;
        } else {
            let new = UpdateOptions::default().blob(&blob);
            let new = match same {
                Some(true) => new.mark_in_sync(),
                Some(false) => new.mark_not_in_sync(),
                None => new,
            };
            held.update(new, None).map_err(plain)?;
        }
        drop(held);
        self.tell(Told::Changed, at);
        Ok(())
    }

    fn take_tag(&self, at: &Rel, key: u64) -> io::Result<()> {
        let path = self.at(at);
        if !fs::symlink_metadata(&path)?.is_dir() {
            // Without the tag, nobody knows any more where the rest would come from.
            Self::hydrate(&path, key)?;
        }
        let mut held = self.hold(&path, key)?;
        if held.info().map_err(plain)?.is_some() {
            held.update(UpdateOptions::default().remove_blob().mark_not_in_sync(), None).map_err(plain)?;
        }
        drop(held);
        self.tell(Told::Changed, at);
        Ok(())
    }

    fn rename(&self, from: &Rel, key: u64, to: &Rel) -> io::Result<()> {
        // Nobody else is kept from it, just as when Explorer does it.
        let file = grab(&self.at(from), key, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)?;
        let is_dir = file.metadata()?.is_dir();
        rename_to(&file, &self.at(to))?;
        drop(file);
        tell_new_name(&below(&self.called, from), &below(&self.called, to), is_dir);
        Ok(())
    }

    fn remove_file(&self, at: &Rel, key: u64) -> io::Result<()> {
        // Nobody can write to it from here on.
        let file = Placeholder::from(grab(&self.at(at), key, FILE_SHARE_READ | FILE_SHARE_DELETE)?);
        let size = as_file(&file, |file| Ok(file.metadata()?.len()))?;
        if !is_as_it_came(file.info().map_err(plain)?.as_ref(), size) {
            return Err(changed());
        }
        remove(File::try_from(file).map_err(plain)?)?;
        self.tell(Told::NoFile, at);
        Ok(())
    }

    fn remove_folder(&self, at: &Rel, key: u64) -> io::Result<()> {
        let path = self.at(at);
        let folder = grab(&path, key, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)?;
        let inside = fs::read_dir(&path)?.collect::<io::Result<Vec<_>>>()?;
        if inside.iter().any(|entry| !entry.file_name().to_str().is_some_and(is_litter)) {
            return Err(io::ErrorKind::DirectoryNotEmpty.into());
        }
        for entry in inside {
            fs::remove_file(entry.path())?;
        }
        remove(folder)?;
        self.tell(Told::NoFolder, at);
        Ok(())
    }

    fn open(&self, at: &Rel) -> io::Result<(File, Version)> {
        // Not while somebody has it open to write.
        let file =
            OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0).open(self.at(at))?;
        let version = version_of(&file)?;
        Ok((file, version))
    }

    fn version(&self, at: &Rel) -> io::Result<Version> {
        let file = File::try_from(Self::peek(&self.at(at))?).map_err(plain)?;
        version_of(&file)
    }

    /// Fetches what somebody wants to keep on this computer, and frees what they don't need here.
    fn tend(&self) -> bool {
        let Some((path, key, wish)) = ({
            let mut wishes = lock(&self.wishes);
            let folder = wishes.iter().find(|(_, wishes)| !wishes.is_empty()).map(|(folder, _)| folder.clone());
            folder.and_then(|folder| {
                let (name, key, wish) = wishes.get_mut(&folder)?.pop()?;
                Some((join(&folder, &name), key, wish))
            })
        }) else {
            return false;
        };
        let result = match wish {
            Wish::Keep => Self::hydrate(&self.at(&path), key),
            Wish::Free => self.free(&self.at(&path), key),
        };
        match result {
            Ok(()) => {
                self.tell(Told::Changed, &path);
                tracing::debug!(path, ?wish, "done as they wish");
            }
            // It is wished for again when the folder is looked at the next time.
            Err(error) => tracing::debug!(path, ?wish, %error, "a wish has to wait"),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_come_back() {
        for tag in ["files household", "item 0191f3b0-0000-7000-8000-000000000001"] {
            let tag: Tag = tag.parse().unwrap();
            let label = Label::read(&Label { tag, size: 12 }.write()).unwrap();
            assert_eq!((label.tag, label.size), (tag, 12));
        }
    }

    #[test]
    fn nothing_happens_to_another_one_at_the_same_place() {
        let place = tempfile::tempdir().unwrap();
        let disk = WindowsDisk::new(place.path()).unwrap();
        let there = |name: &str| place.path().join(name).exists();
        let key = |name: &str| disk.list("").unwrap().into_iter().find(|entry| entry.name == name).unwrap().key;
        fs::write(place.path().join("a.txt"), "a").unwrap();
        fs::create_dir(place.path().join("Trips")).unwrap();
        let (a, trips) = (key("a.txt"), key("Trips"));

        // Somebody puts others there.
        fs::rename(place.path().join("a.txt"), place.path().join("b.txt")).unwrap();
        fs::rename(place.path().join("Trips"), place.path().join("Rome")).unwrap();
        fs::write(place.path().join("a.txt"), "another one").unwrap();
        fs::create_dir(place.path().join("Trips")).unwrap();
        let tag = Tag { node: crate::place::Node::Root, content: None };
        let all = [
            disk.rename("a.txt", a, "c.txt"),
            disk.rename("Trips", trips, "Paris"),
            disk.remove_file("a.txt", a),
            disk.remove_folder("Trips", trips),
            disk.put_tag("a.txt", a, &tag, None),
            disk.take_tag("a.txt", a),
        ];
        for result in all {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
        }
        assert!(["a.txt", "b.txt", "Trips", "Rome"].into_iter().all(there));

        // The ones that are meant can be moved, but not to where something is. Only the letters of a name can change.
        assert_eq!(disk.rename("b.txt", a, "a.txt").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        disk.rename("b.txt", a, "Rome/A long name with ä and 漢字.txt").unwrap();
        assert!(there("Rome/A long name with ä and 漢字.txt"));
        assert_eq!(disk.remove_folder("Rome", trips).unwrap_err().kind(), io::ErrorKind::DirectoryNotEmpty);
        disk.rename("Rome/A long name with ä and 漢字.txt", a, "b.txt").unwrap();
        disk.rename("Rome", trips, "ROME").unwrap();
        assert_eq!(key("ROME"), trips);
        disk.remove_folder("ROME", trips).unwrap();
        assert!(!there("Rome") && there("b.txt"));
    }

    #[test]
    fn a_file_is_found_wherever_it_goes() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path().join("Hub");
        fs::create_dir_all(root.join("Trips/Rome")).unwrap();
        fs::write(root.join("plan.txt"), "a plan").unwrap();
        let disk = WindowsDisk::new(&root).unwrap();
        let key = |name: &str| disk.list("").unwrap().into_iter().find(|entry| entry.name == name).unwrap().key;
        let (plan, trips) = (key("plan.txt"), key("Trips"));
        assert_eq!(disk.find(plan).unwrap().as_deref(), Some("plan.txt"));
        fs::rename(root.join("plan.txt"), root.join("Trips/Rome/new.txt")).unwrap();
        assert_eq!(disk.find(plan).unwrap().as_deref(), Some("Trips/Rome/new.txt"));
        assert_eq!(disk.find(trips).unwrap().as_deref(), Some("Trips"));

        // Out of the folder it goes the same way as into the Recycle Bin.
        fs::rename(root.join("Trips/Rome/new.txt"), place.path().join("new.txt")).unwrap();
        assert_eq!(disk.find(plan).unwrap(), None);
        fs::remove_file(place.path().join("new.txt")).unwrap();
        fs::remove_dir_all(root.join("Trips")).unwrap();
        assert_eq!((disk.find(plan).unwrap(), disk.find(trips).unwrap()), (None, None));
    }
}
