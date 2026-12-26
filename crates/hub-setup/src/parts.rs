//! Puts every part of the app where the system lists programs, as one of its own with its own icon: into the Start menu of
//! Windows, the apps folder of a Mac, or the menu of a Linux desktop.
//!
//! [`keep_parts`] gets all there are, whenever that changes. It writes down what it has put there, for three reasons: only
//! what is different is written again, what somebody has taken out stays out, and nothing is left behind in the end.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

use hub_protocol::file_name;
use serde::{Deserialize, Serialize};

use crate::{is_installed, name, programs_folder};

#[cfg(any(target_os = "macos", test))]
mod bundle;
#[cfg(any(all(unix, not(target_os = "macos")), test))]
mod desktop_entry;
#[cfg(windows)]
mod start_menu;

#[cfg(target_os = "macos")]
use bundle as place;
#[cfg(all(unix, not(target_os = "macos")))]
use desktop_entry as place;
#[cfg(windows)]
use start_menu as place;

/// Where it stands what was put there. It goes with the programs.
const LIST: &str = "parts.json";

/// A part of the app that somebody can open like a program.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Part {
    /// Tells it apart from the others, also after it got another name.
    pub key: String,
    pub name: String,
    /// What it is for, in a few words.
    pub about: String,
    /// What the app starts with to open it. Nothing for the app as a whole.
    pub arguments: Vec<String>,
    /// How the system knows its windows, so that they belong to it.
    pub id: String,
    /// The file with its icon, in the form that this system takes.
    pub icon: PathBuf,
}

/// What was put there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct There {
    file: String,
    /// Stands for everything that was written.
    made_of: u64,
}

type List = BTreeMap<String, There>;

/// Makes the system list exactly these. Does nothing unless this is the installed app.
pub fn keep_parts(parts: &[Part]) -> io::Result<()> {
    if !is_installed() {
        return Ok(());
    }
    let list = programs_folder()?.join(LIST);
    keep(&place::folder()?, &list, &std::env::current_exe()?, parts)
}

/// Takes all of them away.
pub(crate) fn remove_parts(programs: &Path) -> io::Result<()> {
    let folder = place::folder()?;
    for there in read(&programs.join(LIST)).into_values() {
        remove(&folder.join(there.file))?;
    }
    // Only if nothing else is in it. On Linux it is not one of ours.
    if cfg!(any(windows, target_os = "macos")) {
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

fn keep(folder: &Path, list: &Path, app: &Path, parts: &[Part]) -> io::Result<()> {
    let before = read(list);
    let mut now = before.clone();
    let named = names(parts).into_iter().zip(parts);
    let files: BTreeMap<&str, String> = named.map(|(name, part)| (&*part.key, place::file(&name, part))).collect();
    // All of them first, because one can get the name that another one had.
    for (key, there) in &before {
        if files.get(&**key) != Some(&there.file) {
            remove(&folder.join(&there.file))?;
            now.remove(key);
        }
    }
    for part in parts {
        let file = &files[&*part.key];
        let path = folder.join(file);
        let made_of = made_of(part, app);
        // One that is no longer where it was has been taken out by somebody, who does not want it back.
        if now.get(&part.key).is_some_and(|there| there.made_of == made_of || !path.exists()) {
            continue;
        }
        fs::create_dir_all(folder)?;
        remove(&path)?;
        place::write(&path, part, app)?;
        now.insert(part.key.clone(), There { file: file.clone(), made_of });
    }
    if now != before {
        fs::write(list, serde_json::to_vec_pretty(&now)?)?;
    }
    Ok(())
}

fn read(list: &Path) -> List {
    fs::read(list).ok().and_then(|list| serde_json::from_slice(&list).ok()).unwrap_or_default()
}

/// What each of them is called in the folder. Two can have the same name, and most systems do not tell large letters from
/// small ones.
fn names(parts: &[Part]) -> Vec<String> {
    // The app as a whole has its own, also where another part of this program puts it there.
    let mut taken = HashSet::from([name().to_lowercase()]);
    let mut free = |part: &Part| {
        if part.arguments.is_empty() {
            return name().to_owned();
        }
        let mut name = file_name(&part.name);
        for number in 2.. {
            if !name.is_empty() && taken.insert(name.to_lowercase()) {
                break;
            }
            name = file_name(&format!("{} ({number})", part.name));
        }
        name
    };
    parts.iter().map(&mut free).collect()
}

/// The same for as long as nothing about it changes. The drawing of an icon can be another one after an update.
fn made_of(part: &Part, app: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    (part, app, fs::read(&part.icon).ok()).hash(&mut hasher);
    hasher.finish()
}

fn remove(path: &Path) -> io::Result<()> {
    let removed = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn part(key: &str, name: &str) -> Part {
        Part {
            key: key.into(),
            name: name.into(),
            about: String::new(),
            arguments: vec!["--open".into(), key.into()],
            id: format!("PrivateHomeHub.{key}"),
            icon: format!("/icons/{key}.png").into(),
        }
    }

    struct Computer(tempfile::TempDir);

    impl Computer {
        fn keep(&self, parts: &[Part]) {
            keep(&self.menu(), &self.0.path().join(LIST), Path::new("/programs/homehub"), parts).unwrap();
        }

        fn menu(&self) -> PathBuf {
            self.0.path().join("menu")
        }

        fn listed(&self) -> Vec<String> {
            let files = fs::read_dir(self.menu()).unwrap().map(|file| file.unwrap().path());
            let name = |file: PathBuf| {
                let entry = fs::read_to_string(file).unwrap();
                entry.lines().find_map(|line| line.strip_prefix("Name=")).unwrap().to_owned()
            };
            let mut names: Vec<_> = files.map(name).collect();
            names.sort();
            names
        }
    }

    #[test]
    fn the_menu_has_what_there_is() {
        let computer = Computer(tempfile::tempdir().unwrap());
        let (mail, photos) = (part("mail", "Mail"), part("photos", "Photos"));
        computer.keep(&[mail.clone(), photos.clone()]);
        assert_eq!(computer.listed(), ["Mail", "Photos"]);
        // Another name, one that is gone, and a new one.
        computer.keep(&[part("mail", "Letters"), part("screen-1", "Garden")]);
        assert_eq!(computer.listed(), ["Garden", "Letters"]);
        computer.keep(&[]);
        assert!(computer.listed().is_empty());
    }

    #[test]
    fn what_somebody_took_out_stays_out() {
        let computer = Computer(tempfile::tempdir().unwrap());
        let (mail, photos) = (part("mail", "Mail"), part("photos", "Photos"));
        computer.keep(&[mail.clone(), photos.clone()]);
        fs::remove_file(computer.menu().join("PrivateHomeHub.mail.desktop")).unwrap();
        // Also after an update has changed what it is for.
        let mail = Part { about: "Your email".into(), ..mail };
        computer.keep(&[mail, photos]);
        assert_eq!(computer.listed(), ["Photos"]);
    }

    #[test]
    fn every_file_has_a_name_of_its_own() {
        let parts = ["Photos", "photos", "Private Home Hub", "In/out", "", "PHOTOS"].map(|name| part("any", name));
        assert_eq!(names(&parts), ["Photos", "photos (2)", "Private Home Hub (2)", "In_out", "(2)", "PHOTOS (3)"]);
    }
}
