//! Makes a folder on this computer like one on another, for work that goes on there. The hub compares both and says what
//! has to come. The files come packed into one, and everything that they change here is a step that can be undone.

use std::{
    collections::HashMap,
    fs,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use hub_client::protocol::{
    Bytes,
    ai::computers::{FileInFolder, FileLeft, FileToTake, FilesTaken, FilesThere, Step},
};
use tar::{Archive, Builder, EntryType, Header};
use tempfile::NamedTempFile;
use uuid::Uuid;

use crate::{
    asks::{chosen, in_words, on_the_side},
    diff::Changes,
    files::{is_text, put},
    folders::Folders,
    history::{self, History, LARGEST_FILE},
    line::Line,
    parcels::{NO_ROOM, receive},
    place::{inside, name, to_change, walk},
    room,
};

/// Whoever wants to copy more than this has not looked at what lies there.
const MOST_FILES: usize = 20_000;
/// How much comes to the hub before it looks again whether there is room for more, in bytes.
const LOOKS_AFTER: u64 = 64 * 1024 * 1024;
/// How much is written down for undoing at once, in bytes.
const TOGETHER: usize = 32 * 1024 * 1024;

/// What lies in a folder, or in some places in it. What is named itself counts even if `.gitignore` leaves it out.
pub fn compare(
    folders: &Folders,
    history: Option<&History>,
    folder: &str,
    paths: &[String],
) -> Result<FilesThere, String> {
    let folder = chosen(folders, folder)?;
    // Where somebody only borrows this computer, nothing that others put there is private to them.
    let is_lent = folders.space().is_some();
    if !is_lent && folders.is_all_own(&folder) && !history.is_some_and(|history| history.look(&folder)) {
        folders.has_others(&folder);
    }
    let root = inside(&folder, "")?;
    let mut there = FilesThere { is_all_own: folders.is_all_own(&folder), ..FilesThere::default() };
    let everything = [String::new()];
    let mut places = HashMap::new();
    for path in if paths.is_empty() { &everything[..] } else { paths } {
        let place = inside(&folder, path)?;
        if !place.exists() {
            there.missing.push(path.clone());
            continue;
        }
        for entry in walk(&place).build().flatten() {
            if entry.file_type().is_some_and(|kind| kind.is_file()) {
                places.insert(name(&root, entry.path()), entry.into_path());
            }
            if places.len() > MOST_FILES {
                return Err(format!("There are more than {MOST_FILES} files. Name the ones to copy"));
            }
        }
    }
    for (path, place) in places {
        // It may be gone again.
        let Ok((size, content)) = content_of(&place) else { continue };
        there.files.push(FileInFolder { path, size, content });
    }
    there.files.sort_by(|one, other| one.path.cmp(&other.path));
    Ok(there)
}

/// The size of a file and what [`FileInFolder::content`] says about it.
fn content_of(place: &Path) -> io::Result<(u64, Bytes)> {
    let mut file = fs::File::open(place)?;
    let size = file.metadata()?.len();
    // Those are never in the memory as a whole, and nobody looks at how their lines end.
    if size > LARGEST_FILE {
        let mut content = blake3::Hasher::new();
        io::copy(&mut file, &mut content)?;
        return Ok((size, content.finalize().as_bytes().to_vec().into()));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((size, known_by(&bytes)))
}

/// Git writes the same text with other ends of lines on Windows.
fn known_by(bytes: &[u8]) -> Bytes {
    let hash = if is_text(bytes) { blake3::hash(&with_short_ends(bytes)) } else { blake3::hash(bytes) };
    hash.as_bytes().to_vec().into()
}

fn with_short_ends(text: &[u8]) -> Vec<u8> {
    let mut short = Vec::with_capacity(text.len());
    for (at, byte) in text.iter().enumerate() {
        if *byte != b'\r' || text.get(at + 1) != Some(&b'\n') {
            short.push(*byte);
        }
    }
    short
}

fn with_long_ends(text: &[u8]) -> Vec<u8> {
    let mut long = Vec::with_capacity(text.len() + text.len() / 30);
    for byte in with_short_ends(text) {
        if byte == b'\n' {
            long.push(b'\r');
        }
        long.push(byte);
    }
    long
}

/// The lines of a text go on ending the way they do here.
fn as_usual_here(new: Vec<u8>, old: Option<&[u8]>) -> Vec<u8> {
    let is_long = |text: &[u8]| text.windows(2).any(|two| two == b"\r\n");
    if !is_text(&new) {
        return new;
    }
    match old.filter(|old| is_text(old) && old.contains(&b'\n')) {
        Some(old) if is_long(old) => with_long_ends(&new),
        Some(_) => with_short_ends(&new),
        // No other system than Windows can start a script like that.
        None if cfg!(unix) && new.starts_with(b"#!") => with_short_ends(&new),
        None => new,
    }
}

pub async fn send_files(
    worker: &dyn Line,
    folders: &Arc<Folders>,
    folder: String,
    paths: Vec<String>,
    parcel: Uuid,
) -> Result<(), String> {
    let folders = folders.clone();
    let packed = on_the_side(move || pack(&*chosen(&folders, &folder)?, &paths)).await?;
    worker.send(parcel, packed.path()).await.map_err(|error| error.to_string())
}

fn pack(folder: &Path, paths: &[String]) -> Result<NamedTempFile, String> {
    let wrong = |error: io::Error| in_words(&error);
    let packed = NamedTempFile::new().map_err(wrong)?;
    let mut writer = zstd::Encoder::new(packed.as_file(), 3).map_err(wrong)?;
    // Without threads it is only slower.
    let _ = writer.multithread(std::thread::available_parallelism().map_or(1, |cores| cores.get().min(4) as u32));
    let mut parcel = Builder::new(writer);
    for path in paths {
        let wrong = |error: io::Error| format!("{path}: {}", in_words(&error));
        let file = fs::File::open(inside(folder, path)?).map_err(wrong)?;
        let about = file.metadata().map_err(wrong)?;
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(about.len());
        header.set_mode(if is_program(&about) { 0o755 } else { 0o644 });
        // If somebody makes it shorter in the meantime, the rest must not become a mess. The other side sees that it is
        // not what it should be.
        let content = file.chain(io::repeat(0)).take(about.len());
        parcel.append_data(&mut header, path, content).map_err(wrong)?;
    }
    parcel.into_inner().and_then(zstd::Encoder::finish).and_then(|mut file| file.flush()).map_err(wrong)?;
    Ok(packed)
}

#[cfg(unix)]
fn is_program(about: &fs::Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o111 != 0
}

#[cfg(not(unix))]
fn is_program(_: &fs::Metadata) -> bool {
    false
}

/// Whoever can read it can start it from now on.
#[cfg(unix)]
fn make_program(place: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(place)?.permissions().mode();
    fs::set_permissions(place, fs::Permissions::from_mode(mode | (mode & 0o444) >> 2))
}

#[cfg(not(unix))]
fn make_program(_: &Path) -> io::Result<()> {
    Ok(())
}

/// What the hub wants to have in a folder here.
pub struct Wanted {
    pub folder: String,
    pub files: Vec<FileToTake>,
    pub parcel: Option<Uuid>,
    pub is_all_own: bool,
    pub step: Step,
}

pub async fn take_files(
    worker: &dyn Line,
    folders: &Arc<Folders>,
    history: Option<Arc<History>>,
    wanted: Wanted,
) -> Result<FilesTaken, String> {
    // Before anything comes, so that nothing travels in vain.
    chosen(folders, &wanted.folder)?;
    let coming = match wanted.parcel {
        Some(parcel) => {
            let coming = NamedTempFile::new().map_err(|error| in_words(&error))?;
            let mut file = tokio::fs::File::from_std(coming.reopen().map_err(|error| in_words(&error))?);
            receive(worker, folders, Path::new(&wanted.folder), parcel, &mut file).await?;
            Some(coming)
        }
        None => None,
    };
    let folders = folders.clone();
    on_the_side(move || {
        let folder = chosen(&folders, &wanted.folder)?;
        if !wanted.is_all_own {
            folders.has_others(&folder);
        }
        let room = folders.is_the_hub().then_some(0);
        let packed = coming.as_ref().map(NamedTempFile::path);
        unpack(&folder, history.as_deref(), room, packed, &wanted.files, &wanted.step)
    })
    .await
}

/// `room` is there where the disk must not become full. Either a file becomes exactly what it should be, or it stays as it is.
fn unpack(
    folder: &Path,
    history: Option<&History>,
    room: Option<u64>,
    packed: Option<&Path>,
    files: &[FileToTake],
    step: &Step,
) -> Result<FilesTaken, String> {
    let (root, changes) = (inside(folder, "")?, Changes::none());
    let mut taking = Taking { folder, root, history, step, room, done: vec![], size: 0, changes };
    let mut left = Vec::new();
    let mut stays = |path: &str, why: String| left.push(FileLeft { path: path.into(), why });
    let mut open: HashMap<&str, &FileToTake> = HashMap::new();
    for file in files {
        match file.after {
            Some(_) => drop(open.insert(&file.path, file)),
            None => taking.delete(file).unwrap_or_else(|why| stays(&file.path, why)),
        }
    }
    if let Some(packed) = packed {
        let broken = |error: io::Error| format!("The files didn't arrive in one piece: {error}");
        let reader = BufReader::new(fs::File::open(packed).map_err(broken)?);
        let mut parcel = Archive::new(zstd::Decoder::with_buffer(reader).map_err(broken)?);
        for entry in parcel.entries().map_err(broken)? {
            let mut entry = entry.map_err(broken)?;
            let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let Some(file) = open.remove(path.as_str()) else { continue };
            let is_program = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
            let size = entry.size();
            taking.take(file, &mut entry, size, is_program).unwrap_or_else(|why| stays(&file.path, why));
        }
    }
    for path in open.into_keys() {
        stays(path, "It didn't arrive".into());
    }
    taking.write_down();
    left.sort_by(|one, other| one.path.cmp(&other.path));
    Ok(FilesTaken { changes: taking.changes.shown, left })
}

/// What was in a file. None if it was not there.
type Was = Option<Content>;

enum Content {
    Known(Vec<u8>),
    TooLarge,
}

impl Content {
    fn of(place: &Path) -> io::Result<Was> {
        match fs::metadata(place) {
            Ok(about) if about.len() > LARGEST_FILE => Ok(Some(Self::TooLarge)),
            Ok(_) => Ok(Some(Self::Known(fs::read(place)?))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Self::Known(bytes) => bytes,
            Self::TooLarge => &[],
        }
    }

    fn to_keep(&self) -> history::Content<'_> {
        match self {
            Self::Known(bytes) => history::Content::Known(bytes),
            Self::TooLarge => history::Content::TooLarge,
        }
    }
}

struct Taking<'a> {
    folder: &'a Path,
    /// Where that really is.
    root: PathBuf,
    history: Option<&'a History>,
    step: &'a Step,
    /// How much can still come before somebody has to look whether there is room for more. None if nobody has to.
    room: Option<u64>,
    /// How files were before and how they are now, until it is written down.
    done: Vec<(String, Was, Was)>,
    /// How large that has become, in bytes.
    size: usize,
    changes: Changes,
}

impl Taking<'_> {
    /// Where a file goes, if it is still like the hub has seen it. None if it is already as it should be.
    fn place(&self, file: &FileToTake) -> Result<Option<PathBuf>, String> {
        let place = to_change(self.folder, &file.path)?;
        let now = match content_of(&place) {
            Ok((_, content)) => Some(content),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(in_words(&error)),
        };
        match &now {
            now if *now == file.after => Ok(None),
            now if *now == file.before => Ok(Some(place)),
            Some(_) if file.before.is_none() => Err("There is already another file with this name".into()),
            _ => Err("It was changed in the meantime".into()),
        }
    }

    fn delete(&mut self, file: &FileToTake) -> Result<(), String> {
        let Some(place) = self.place(file)? else { return Ok(()) };
        let old = Content::of(&place).map_err(|error| in_words(&error))?;
        fs::remove_file(&place).map_err(|error| in_words(&error))?;
        // Neither do the folders stay that were only there for it.
        let around = place.ancestors().skip(1).take_while(|around| *around != self.root);
        let _ = around.map(fs::remove_dir).take_while(io::Result::is_ok).count();
        self.has_done(&file.path, old, None);
        Ok(())
    }

    fn take(&mut self, file: &FileToTake, new: &mut impl Read, size: u64, is_program: bool) -> Result<(), String> {
        let wrong = |error: io::Error| in_words(&error);
        let changed = || Err("It was changed while it was copied".into());
        if let Some(room) = self.room {
            if room < size && room::is_full(&self.root, size) {
                return Err(NO_ROOM.into());
            }
            self.room = Some(room.checked_sub(size).unwrap_or(LOOKS_AFTER));
        }
        let Some(place) = self.place(file)? else { return Ok(()) };
        let old = Content::of(&place).map_err(wrong)?;
        let new = if size > LARGEST_FILE {
            let around = place.parent().unwrap_or(&self.root);
            fs::create_dir_all(around).map_err(wrong)?;
            let mut coming = tempfile::Builder::new().prefix(".coming-").tempfile_in(around).map_err(wrong)?;
            io::copy(new, coming.as_file_mut()).map_err(wrong)?;
            if Some(content_of(coming.path()).map_err(wrong)?.1) != file.after {
                return changed();
            }
            // Files that are only for a moment are for nobody else, and this one is an ordinary one from now on.
            let usual = fs::OpenOptions::new().append(true).create(true).open(&place);
            let usual = usual.and_then(|file| file.metadata()).map_err(wrong)?.permissions();
            let there = coming.persist(&place).map_err(|error| wrong(error.error))?;
            there.set_permissions(usual).map_err(wrong)?;
            Content::TooLarge
        } else {
            let mut bytes = Vec::with_capacity(size as usize);
            new.read_to_end(&mut bytes).map_err(wrong)?;
            if Some(known_by(&bytes)) != file.after {
                return changed();
            }
            let bytes = as_usual_here(bytes, old.as_ref().map(Content::bytes));
            put(&place, &file.path, &bytes)?;
            Content::Known(bytes)
        };
        if is_program || old.is_none() && new.bytes().starts_with(b"#!") {
            make_program(&place).map_err(wrong)?;
        }
        self.has_done(&file.path, old, Some(new));
        Ok(())
    }

    fn has_done(&mut self, path: &str, before: Was, after: Was) {
        self.changes.add(path.to_owned(), before.as_ref().map(Content::bytes), after.as_ref().map(Content::bytes));
        self.size += [&before, &after].into_iter().flatten().map(|content| content.bytes().len()).sum::<usize>();
        self.done.push((path.to_owned(), before, after));
        if self.size > TOGETHER {
            self.write_down();
        }
    }

    fn write_down(&mut self) {
        let done = std::mem::take(&mut self.done);
        self.size = 0;
        let Some(history) = self.history.filter(|_| !done.is_empty()) else { return };
        let files = done.iter().map(|(path, was, is)| {
            (path.as_str(), was.as_ref().map(Content::to_keep), is.as_ref().map(Content::to_keep))
        });
        let files: Vec<_> = files.collect();
        history.keep_all(self.step, self.folder, &files);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Two {
        place: tempfile::TempDir,
        history: History,
        steps: usize,
    }

    impl Two {
        fn new() -> Self {
            // Its name must not begin with a point.
            let place = tempfile::Builder::new().prefix("copies").tempdir().unwrap();
            let history = History::open(&place.path().join("history")).unwrap();
            for side in ["one", "other"] {
                fs::create_dir(place.path().join(side)).unwrap();
            }
            Self { place, history, steps: 0 }
        }

        fn at(&self, path: &str) -> PathBuf {
            self.place.path().join(path)
        }

        fn write(&self, path: &str, content: impl AsRef<[u8]>) {
            let place = self.at(path);
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::write(place, content).unwrap();
        }

        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.at(path)).unwrap_or_else(|_| "nothing".into())
        }

        fn there(&self, side: &str, paths: &[&str]) -> FilesThere {
            let folders = Folders::open(self.at("folders.json"), Uuid::nil());
            folders.choose(&self.at(side)).unwrap();
            let paths: Vec<_> = paths.iter().map(|path| (*path).to_owned()).collect();
            compare(&folders, None, self.at(side).to_str().unwrap(), &paths).unwrap()
        }

        /// Makes the other side like the first one.
        fn copy(&mut self) -> (FilesTaken, Step) {
            let known = |side: &str| {
                self.there(side, &[]).files.into_iter().map(|file| (file.path, file.content)).collect::<HashMap<_, _>>()
            };
            let (one, mut other) = (known("one"), known("other"));
            let packed = pack(&self.at("one"), &one.keys().cloned().collect::<Vec<_>>()).unwrap();
            let mut files: Vec<_> = one
                .into_iter()
                .map(|(path, after)| FileToTake { before: other.remove(&path), path, after: Some(after) })
                .collect();
            files.extend(other.into_iter().map(|(path, was)| FileToTake { path, before: Some(was), after: None }));
            self.take(Some(packed.path()), &files)
        }

        fn take(&mut self, packed: Option<&Path>, files: &[FileToTake]) -> (FilesTaken, Step) {
            self.steps += 1;
            let step = Step { conversation: Uuid::nil(), call: self.steps.to_string() };
            (unpack(&self.at("other"), Some(&self.history), None, packed, files, &step).unwrap(), step)
        }
    }

    #[test]
    fn one_folder_becomes_like_the_other_and_goes_back() {
        let mut two = Two::new();
        two.write("one/.gitignore", "build\n.env\n");
        two.write("one/src/main.rs", "fn main() {}\n");
        two.write("one/build/app", "large");
        two.write("one/.env", "SECRET=1");
        two.write("one/run.sh", "#!/bin/sh\r\necho hi\r\n");
        two.write("one/movie", vec![1; LARGEST_FILE as usize + 1]);
        two.write("other/.gitignore", "build\r\n.env\r\n");
        two.write("other/src/main.rs", "// Nothing yet\r\nfn main() {}\r\n");
        two.write("other/old/way.rs", "old\n");
        let (taken, step) = two.copy();
        assert_eq!(taken.left, []);
        let paths: Vec<_> = taken.changes.iter().map(|change| &*change.path).collect();
        assert_eq!(paths.len(), 4, "{paths:?}");

        // Lines go on ending the way they did there, and a script can be started.
        assert_eq!(two.read("other/src/main.rs"), "fn main() {}\r\n");
        assert_eq!(two.read("other/.gitignore"), "build\r\n.env\r\n");
        assert_eq!(fs::metadata(two.at("other/movie")).unwrap().len(), LARGEST_FILE + 1);
        #[cfg(unix)]
        {
            assert_eq!(two.read("other/run.sh"), "#!/bin/sh\necho hi\n");
            assert!(is_program(&fs::metadata(two.at("other/run.sh")).unwrap()));
        }
        assert!(!two.at("other/old").exists() && !two.at("other/build").exists() && !two.at("other/.env").exists());
        let (one, other) = (two.there("one", &[]), two.there("other", &[]));
        let known = |there: FilesThere| there.files.into_iter().map(|file| (file.path, file.content));
        assert!(known(one).eq(known(other)));

        // What is named comes along, and what isn't there is said.
        let named = two.there("one", &["build", ".env", "src/other.rs"]);
        assert_eq!(named.files.iter().map(|file| &*file.path).collect::<Vec<_>>(), [".env", "build/app"]);
        assert_eq!(named.missing, ["src/other.rs"]);

        two.history.undo(&two.at("other"), &[step], false, false).unwrap();
        assert_eq!(two.read("other/src/main.rs"), "// Nothing yet\r\nfn main() {}\r\n");
        assert_eq!(two.read("other/old/way.rs"), "old\n");
        assert!(!two.at("other/run.sh").exists() && !two.at("other/movie").exists());
    }

    #[test]
    fn nothing_is_lost_that_the_hub_did_not_know() {
        let mut two = Two::new();
        two.write("one/a.txt", "new");
        two.write("one/b.txt", "new");
        two.write("other/a.txt", "changed in the meantime");
        two.write("other/c.txt", "changed as well");
        let packed = pack(&two.at("one"), &["a.txt".into(), "b.txt".into()]).unwrap();
        let file = |path: &str, before: Option<&str>, after: Option<&str>| {
            let known = |text: Option<&str>| text.map(|text| known_by(text.as_bytes()));
            FileToTake { path: path.into(), before: known(before), after: known(after) }
        };
        let files = [
            file("a.txt", None, Some("new")),
            file("b.txt", None, Some("something else")),
            file("c.txt", Some("old"), None),
            file("d.txt", None, Some("new")),
            file(".git/hooks/pre-commit", None, Some("new")),
            file("../out.txt", None, Some("new")),
        ];
        let (taken, _) = two.take(Some(packed.path()), &files);
        let left: Vec<_> = taken.left.iter().map(|left| (&*left.path, &*left.why)).collect();
        assert_eq!(
            left,
            [
                ("../out.txt", "It didn't arrive"),
                (".git/hooks/pre-commit", "It didn't arrive"),
                ("a.txt", "There is already another file with this name"),
                ("b.txt", "It was changed while it was copied"),
                ("c.txt", "It was changed in the meantime"),
                ("d.txt", "It didn't arrive"),
            ]
        );
        assert!(taken.changes.is_empty());
        assert_eq!(two.read("other/a.txt"), "changed in the meantime");
        assert_eq!(two.read("other/b.txt"), "nothing");
        let gone = [file(".git/config", Some("x"), None), file("../one/a.txt", Some("new"), None)];
        assert_eq!(two.take(None, &gone).0.left.len(), 2);
        assert_eq!(two.read("one/a.txt"), "new");
    }
}
