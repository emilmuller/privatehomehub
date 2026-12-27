//! What the person asks this computer for in an app: in the one that runs here, or through the hub in one on another of
//! their devices. The AI has tools of its own.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use hub_client::protocol::ai::{
    computer::{ComputerNews, Surroundings},
    computers::{Ask, ChosenFolder, FileThere, FolderThere, FoldersThere, Step, StepsThere, Undone},
};
use serde::Serialize;
use serde_json::Value;

use crate::{
    commands::Happened,
    copies::compare,
    folder::look_around,
    folders::{Folders, Inside},
    history::History,
    parcels::measure,
    place::{bring_in, free_name, inside, name, names},
    tools::Tools,
};

/// Larger files do not go through the hub.
const LARGEST_FILE: u64 = 16 * 1024 * 1024;

type Told = Result<Value, String>;

fn told(answer: impl Serialize) -> Told {
    serde_json::to_value(answer).map_err(|error| error.to_string())
}

impl Tools {
    /// `is_here` says that somebody asks at this computer. The others can only do what they have been allowed here. What
    /// goes wrong is said in words for people.
    pub async fn answer(&self, ask: Ask, is_here: bool) -> Told {
        let (folders, history) = (self.folders.clone(), self.history.clone());
        match ask {
            Ask::StopCommand { conversation, number } => {
                self.commands.stop_for_the_person(conversation, number);
                told(())
            }
            Ask::Undo { folder, steps, again, anyway } => {
                let first = steps.first().cloned();
                let other = folders.freedom(Path::new(&folder)).is_none().then(|| folder.clone());
                let undone = on_the_side(move || undo(&folders, history, &folder, &steps, again, anyway)).await?;
                if let (Undone::Done(files), Some(step)) = (&undone, first)
                    && !files.is_empty()
                {
                    let what = if again { "redone your changes to" } else { "undone your changes to" };
                    let place = other.map(|folder| format!(" in {folder}")).unwrap_or_default();
                    let text = format!("The person has {what} {}{place}.", files.join(", "));
                    self.commands.happened(Happened::News(step.conversation, ComputerNews { text, now: false }));
                }
                told(undone)
            }
            ask => on_the_side(move || answer(&folders, history, ask, is_here)).await,
        }
    }
}

/// Files can take a while, so they are not for the threads that everything else runs on.
pub async fn on_the_side<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())?
}

fn answer(folders: &Folders, history: Option<Arc<History>>, ask: Ask, is_here: bool) -> Told {
    let may_choose = || match is_here || folders.is_shared() {
        _ if folders.is_the_hub() => Err("The hub only has folders for chats"),
        true => Ok(()),
        false => {
            Err("This computer can't be used from your other devices. Turn that on there, in Settings > Computers")
        }
    };
    match ask {
        Ask::LookAround { folder, .. } => {
            let folder = chosen(folders, &folder)?;
            let mut around = look_around(&folder)?;
            if folders.is_own(&folder) {
                // Where somebody only borrows this computer, nothing that others put there is private to them.
                if !history.is_some_and(|history| history.look(&folder)) && folders.space().is_none() {
                    folders.has_others(&folder);
                }
                // A repository around it has nothing to do with it.
                around = Surroundings { is_all_own: folders.is_all_own(&folder), branch: None, ..around };
                return told(around);
            }
            // The first look at a large folder takes a moment. The first command does not have to wait for it.
            let folder = folder.to_path_buf();
            std::thread::spawn(move || history.map(|history| history.look(&folder)));
            told(around)
        }
        Ask::Folders { folder } => {
            may_choose()?;
            told(folders_in(folder.as_deref(), folders)?)
        }
        Ask::NewFolder { name, within } => {
            may_choose()?;
            let within = within.map_or_else(|| folders.documents().join(PROJECTS), PathBuf::from);
            in_reach(folders, &within)?;
            let folder = new_folder(&name, &within).map_err(|error| in_words(&error))?;
            told(folder.to_string_lossy())
        }
        Ask::OwnFolder { conversation, name, is_from_here } => {
            let may = is_here || is_from_here || folders.is_shared() || folders.is_the_hub();
            if !folders.is_for_every_chat() || !may {
                return Err(
                    "This computer isn't used in every chat. Turn that on there, in Settings > Computers".into()
                );
            }
            let make = |taken: &HashSet<PathBuf>| {
                let folder = own_folder(folders.documents(), &name, taken)?;
                // From now on, everything that somebody else puts there is noticed.
                history.map(|history| history.look(&folder));
                Ok(folder)
            };
            let folder = folders.own(conversation, make).and_then(|folder| folders.enter(folder));
            told(folder.map_err(|error| in_words(&error))?.to_string_lossy())
        }
        Ask::UseFolder { folder, freedom } => {
            in_reach(folders, Path::new(&folder))?;
            let folder = folders.enter(PathBuf::from(folder)).map_err(|error| in_words(&error))?;
            let known = folders.freedom(&folder);
            if known.is_none() || freedom.is_some_and(|freedom| Some(freedom) != known) {
                may_choose()?;
            }
            if !folder.is_absolute() {
                return Err("This isn't a complete path to a folder".into());
            }
            fs::read_dir(&*folder).map_err(|error| in_words(&error))?;
            let chosen = match freedom {
                Some(freedom) => folders.set_freedom(&folder, freedom),
                None => folders.choose(&folder),
            };
            told(chosen.map_err(|error| in_words(&error))?.freedom)
        }
        Ask::ChosenFolders => {
            let chosen = folders.mine().into_iter().map(|chosen| ChosenFolder {
                folder: chosen.folder.to_string_lossy().into_owned(),
                freedom: chosen.freedom,
            });
            told(chosen.collect::<Vec<_>>())
        }
        // Less is fine from anywhere.
        Ask::ForgetFolder { folder } => told(folders.forget(Path::new(&folder)).map_err(|error| in_words(&error))?),
        Ask::Names { folder } => told(names(&chosen(folders, &folder)?)),
        Ask::ReadFile { folder, path } => {
            let path = inside(&chosen(folders, &folder)?, &path)?;
            let size = fs::metadata(&path).map_err(|error| in_words(&error))?.len();
            if !is_here && size > LARGEST_FILE {
                return Err("This file is too large to open from another device".into());
            }
            let data = fs::read(&path).map_err(|error| in_words(&error))?.into();
            told(FileThere { path: path.to_string_lossy().into_owned(), data })
        }
        Ask::AddFile { folder, name, data } => {
            let folder = chosen(folders, &folder)?;
            // Only the name itself, wherever the file has been.
            let own = name.rsplit(['/', '\\']).next().map(tame).filter(|name| !name.is_empty());
            let own = own.unwrap_or_else(|| "file".into());
            let (called, mut new) = free_name(&folder, OsStr::new(&own)).map_err(|error| in_words(&error))?;
            io::Write::write_all(&mut new, &data.0).map_err(|error| in_words(&error))?;
            folders.has_others(&folder);
            told(called)
        }
        Ask::BringIn { folder, file } if is_here => {
            let folder = chosen(folders, &folder)?;
            folders.has_others(&folder);
            told(bring_in(&folder, Path::new(&file)).map_err(|error| in_words(&error))?)
        }
        Ask::BringIn { .. } => Err("This file is on another computer".into()),
        Ask::Steps { steps } => {
            let Some(history) = history else { return told(StepsThere::default()) };
            let undone: Vec<bool> = steps.iter().filter_map(|step| history.is_undone(step)).collect();
            let is_undone = (!undone.is_empty()).then(|| undone.iter().all(|undone| *undone));
            told(StepsThere { changes: history.together(&steps).unwrap_or_default(), is_undone })
        }
        Ask::Measure { folder, path } => told(measure(folders, &folder, &path)?),
        Ask::Compare { folder, paths } => told(compare(folders, history.as_deref(), &folder, &paths)?),
        // They need more than the files.
        Ask::Undo { .. }
        | Ask::StopCommand { .. }
        | Ask::Fetch { .. }
        | Ask::Send { .. }
        | Ask::SendFiles { .. }
        | Ask::TakeFiles { .. } => Err("This can't be done here".into()),
    }
}

/// Whoever borrows this computer only gets to their own folders.
fn in_reach(folders: &Folders, folder: &Path) -> Result<(), String> {
    match folders.is_in_reach(folder) {
        true => Ok(()),
        false => Err("This computer belongs to someone else, so you can only use your own folders there".into()),
    }
}

pub fn chosen<'a>(folders: &'a Folders, folder: &str) -> Result<Inside<'a>, String> {
    let folder = PathBuf::from(folder);
    match folders.freedom(&folder) {
        Some(_) => folders.enter(folder).map_err(|error| in_words(&error)),
        None => Err("This folder wasn't selected on this computer".into()),
    }
}

fn undo(
    folders: &Folders,
    history: Option<Arc<History>>,
    folder: &str,
    steps: &[Step],
    again: bool,
    anyway: bool,
) -> Result<Undone, String> {
    let history = history.ok_or("Changes weren't recorded on this computer, so they can't be undone")?;
    in_reach(folders, Path::new(folder))?;
    let inside = chosen(folders, folder);
    let folder = match &inside {
        Ok(folder) => folder,
        // The person has allowed it once for these.
        Err(_) if history.were_in(Path::new(folder), steps) => Path::new(folder),
        Err(why) => return Err(why.clone()),
    };
    history.undo(folder, steps, again, anyway).map_err(|error| error.to_string())
}

pub fn in_words(error: &io::Error) -> String {
    match error.kind() {
        // Apple protects some folders, and asks on the screen of that computer.
        io::ErrorKind::PermissionDenied if cfg!(target_os = "macos") => {
            "macOS doesn't allow access to this folder. Allow it on that Mac in System Settings > Privacy & Security > \
             Files & Folders, or use a folder outside Desktop, Documents and Downloads"
                .into()
        }
        io::ErrorKind::PermissionDenied => "You don't have access to this folder".into(),
        io::ErrorKind::NotFound => "It isn't there anymore".into(),
        _ => error.to_string(),
    }
}

/// Where the projects of somebody are who has not chosen anything else.
const PROJECTS: &str = "Projects";

/// A new folder for one conversation, where the person finds it again.
fn own_folder(documents: &Path, name: &str, taken: &HashSet<PathBuf>) -> io::Result<PathBuf> {
    /// Windows does not get along with long paths.
    const LONGEST: usize = 48;
    let mut name = tame(name);
    if name.len() > LONGEST {
        let cut = &name[..name.floor_char_boundary(LONGEST)];
        name = tame(cut.rsplit_once(' ').map_or(cut, |(words, _)| words));
    }
    if name.is_empty() {
        name = jiff::ZonedDateTime::now().date().to_string();
    }
    let all = documents.join("Assistant");
    fs::create_dir_all(&all)?;
    let mut number = 1;
    loop {
        let folder = all.join(if number == 1 { name.clone() } else { format!("{name} ({number})") });
        if taken.contains(&folder) {
            number += 1;
            continue;
        }
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

/// If there is one with that name already, it is meant.
fn new_folder(name: &str, within: &Path) -> io::Result<PathBuf> {
    let name = Some(tame(name)).filter(|name| !name.is_empty()).unwrap_or_else(|| "New project".into());
    let folder = within.join(name);
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Windows does not take some letters, and neither a point at the end.
pub fn tame(name: &str) -> String {
    let is_bad = |letter: char| letter.is_control() || r#"<>:"/\|?*"#.contains(letter);
    let name: String = name.chars().map(|letter| if is_bad(letter) { ' ' } else { letter }).collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(['.', ' ']).to_owned()
}

/// An empty path is the place around all others: the drives of Windows, or `/`.
fn folders_in(folder: Option<&str>, all: &Folders) -> Result<FoldersThere, String> {
    let folder = match folder {
        // For somebody who borrows this computer, their space is all there is.
        None | Some("") if all.space().is_some() => all.documents().to_owned(),
        Some("") if cfg!(windows) => {
            let drives = (b'A'..=b'Z').map(|letter| format!("{}:\\", letter as char));
            let there = drives.filter(|drive| Path::new(drive).is_dir());
            let folders = there.map(|path| FolderThere { name: path.clone(), path, is_project: false }).collect();
            return Ok(FoldersThere { folder: String::new(), around: None, folders });
        }
        Some("") => PathBuf::from("/"),
        Some(folder) => PathBuf::from(folder),
        None => dirs::home_dir().unwrap_or_else(|| "/".into()),
    };
    in_reach(all, &folder)?;
    let there = fs::read_dir(&folder).map_err(|error| in_words(&error))?.flatten();
    let folders = there.filter(|entry| entry.path().is_dir() && !is_hidden(entry)).map(|entry| {
        let path = entry.path();
        let name = name(&folder, &path);
        FolderThere { name, is_project: is_project(&path), path: path.to_string_lossy().into_owned() }
    });
    let mut folders: Vec<_> = folders.collect();
    folders.sort_by_cached_key(|folder| folder.name.to_lowercase());
    let around = match folder.parent() {
        _ if all.space().is_some_and(|space| folder == space) => None,
        Some(around) => Some(around.to_string_lossy().into_owned()),
        None if cfg!(windows) => Some(String::new()),
        None => None,
    };
    Ok(FoldersThere { folder: folder.to_string_lossy().into_owned(), around, folders })
}

fn is_hidden(entry: &fs::DirEntry) -> bool {
    #[cfg(windows)]
    {
        const HIDDEN_OR_OF_THE_SYSTEM: u32 = 0x2 | 0x4;
        let about = entry.metadata().map(|about| std::os::windows::fs::MetadataExt::file_attributes(&about));
        if about.is_ok_and(|about| about & HIDDEN_OR_OF_THE_SYSTEM != 0) {
            return true;
        }
    }
    entry.file_name().to_string_lossy().starts_with('.')
}

/// Whether something in it says that somebody makes something there. Its own files are enough to know that.
fn is_project(folder: &Path) -> bool {
    const SIGNS: [&str; 14] = [
        ".git",
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
        "go.mod",
        "Package.swift",
        "pubspec.yaml",
        "build.gradle",
        "build.gradle.kts",
        "pom.xml",
        "CMakeLists.txt",
        "AGENTS.md",
        "CLAUDE.md",
        "index.html",
    ];
    SIGNS.iter().any(|sign| folder.join(sign).exists())
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::ai::Freedom;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn somebody_else_only_finds_their_own_folders() {
        let place = tempfile::tempdir().unwrap();
        let space = place.path().join("space");
        fs::create_dir_all(space.join("Shop")).unwrap();
        fs::write(place.path().join("secret.txt"), "secret").unwrap();
        let folders = Folders::of_somebody_else(place.path().join("folders.json"), Uuid::now_v7(), space.clone());
        let ask = |ask: Ask| answer(&folders, None, ask, false);
        let path = |folder: &Path| folder.to_str().unwrap().to_owned();
        for start in [None, Some(String::new()), Some(path(&space))] {
            let there: FoldersThere = serde_json::from_value(ask(Ask::Folders { folder: start }).unwrap()).unwrap();
            assert!(there.around.is_none() && there.folders.len() == 1 && there.folders[0].name == "Shop", "{there:?}");
        }
        let around = path(place.path());
        assert!(ask(Ask::Folders { folder: Some(around.clone()) }).is_err());
        assert!(ask(Ask::NewFolder { name: "x".into(), within: Some(around.clone()) }).is_err());
        assert!(ask(Ask::UseFolder { folder: around, freedom: None }).is_err());
        let new = ask(Ask::NewFolder { name: "Garden".into(), within: None }).unwrap();
        assert_eq!(new, json!(path(&space.join(PROJECTS).join("Garden"))));
        let own = Ask::OwnFolder { conversation: Uuid::now_v7(), name: String::new(), is_from_here: false };
        let own = ask(own).unwrap();
        assert!(Path::new(own.as_str().unwrap()).starts_with(&space));
        // They choose which of those their AI uses, like anywhere else.
        let garden = new.as_str().unwrap().to_owned();
        ask(Ask::UseFolder { folder: garden.clone(), freedom: Some(Freedom::Ask) }).unwrap();
        let chosen = || serde_json::from_value::<Vec<ChosenFolder>>(ask(Ask::ChosenFolders).unwrap()).unwrap();
        assert_eq!(chosen(), [ChosenFolder { folder: garden.clone(), freedom: Freedom::Ask }]);
        ask(Ask::ForgetFolder { folder: garden }).unwrap();
        assert_eq!(chosen(), []);
        let read = |file: &str| Ask::ReadFile { folder: own.as_str().unwrap().into(), path: file.into() };
        assert!(
            ask(read("../../../secret.txt")).is_err() && ask(read(&path(&place.path().join("secret.txt")))).is_err()
        );
    }

    #[test]
    fn other_devices_can_only_do_what_was_allowed_here() {
        let place = tempfile::tempdir().unwrap();
        let (shop, garden) = (place.path().join("shop"), place.path().join("garden"));
        fs::create_dir_all(&shop).unwrap();
        fs::create_dir_all(garden.join(".git")).unwrap();
        let folders = Folders::open(place.path().join("config/folders.json"), Uuid::now_v7());
        folders.choose(&shop).unwrap();
        let path = |folder: &Path| folder.to_str().unwrap().to_owned();
        let use_it = |folder: &Path, freedom| Ask::UseFolder { folder: path(folder), freedom };
        let from_afar = |ask: Ask| answer(&folders, None, ask, false);

        // A folder that was chosen here works from everywhere, but not more freely than somebody has said here.
        assert_eq!(from_afar(use_it(&shop, None)).unwrap(), json!("files"));
        assert_eq!(from_afar(use_it(&shop, Some(Freedom::Files))).unwrap(), json!("files"));
        assert!(from_afar(use_it(&shop, Some(Freedom::Everything))).is_err());
        assert!(from_afar(use_it(&garden, None)).is_err());
        assert!(from_afar(Ask::Folders { folder: Some(path(place.path())) }).is_err());
        assert!(from_afar(Ask::Names { folder: path(&garden) }).is_err());

        folders.share(true).unwrap();
        let there = from_afar(Ask::Folders { folder: Some(path(place.path())) }).unwrap();
        let there: FoldersThere = serde_json::from_value(there).unwrap();
        let seen: Vec<_> = there.folders.iter().map(|folder| (&*folder.name, folder.is_project)).collect();
        assert_eq!(seen, [("config", false), ("garden", true), ("shop", false)]);
        assert_eq!(from_afar(use_it(&garden, Some(Freedom::Everything))).unwrap(), json!("everything"));
        let new = from_afar(Ask::NewFolder { name: " My: app. ".into(), within: Some(path(place.path())) }).unwrap();
        assert_eq!(new, json!(path(&place.path().join("My app"))));

        // Files come in without replacing others, and nothing gets out of the folder.
        let add = |name: &str| Ask::AddFile { folder: path(&shop), name: name.into(), data: b"1".to_vec().into() };
        assert_eq!(from_afar(add("C:\\Users\\bob\\list.csv")).unwrap(), json!("list.csv"));
        assert_eq!(from_afar(add("../../list.csv")).unwrap(), json!("list (2).csv"));
        let read = |file: &str| Ask::ReadFile { folder: path(&shop), path: file.into() };
        let file: FileThere = serde_json::from_value(from_afar(read("list.csv")).unwrap()).unwrap();
        assert_eq!(file.data.0, b"1");
        assert!(from_afar(read("../config/folders.json")).is_err());
        assert!(from_afar(Ask::BringIn { folder: path(&shop), file: "/etc/hostname".into() }).is_err());
    }
}
