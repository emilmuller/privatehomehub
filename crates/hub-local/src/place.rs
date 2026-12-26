//! Where the AI may go in a folder.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Component, Path, PathBuf},
};

use hub_client::protocol::numbered;
use ignore::WalkBuilder;

/// Where a path inside the folder really leads. Links that point out of the folder are not followed.
pub fn inside(folder: &Path, path: &str) -> Result<PathBuf, String> {
    let wrong = |error: std::io::Error| format!("{path}: {error}");
    let outside = || format!("{path} is outside the folder that the person selected");
    let root = folder.canonicalize().map_err(|error| format!("The folder can't be opened: {error}"))?;
    let given = Path::new(path);
    // Models like to write down complete paths.
    let given = given.strip_prefix(folder).or_else(|_| given.strip_prefix(&root)).unwrap_or(given);
    if given.components().any(|part| !matches!(part, Component::Normal(_) | Component::CurDir)) {
        return Err(outside());
    }
    // The last part may not be there yet, but whatever is there must not lead away.
    let mut there = root.join(given);
    let mut missing: Vec<OsString> = Vec::new();
    while fs::symlink_metadata(&there).is_err() {
        let Some(name) = there.file_name().map(ToOwned::to_owned) else { return Err(outside()) };
        missing.push(name);
        there.pop();
    }
    let mut place = there.canonicalize().map_err(wrong)?;
    if !place.starts_with(&root) {
        return Err(outside());
    }
    // What is above the folder itself was looked at when somebody went into it.
    if place.ancestors().take_while(|above| above.starts_with(&root)).any(is_of_a_hub) {
        return Err(format!("{path} belongs to the hub itself and can't be accessed this way"));
    }
    place.extend(missing.into_iter().rev());
    Ok(place)
}

/// Another folder that the person has allowed for something. If it is a link, they were asked about the wrong one.
pub fn elsewhere(folder: &str, is_new: bool) -> Result<PathBuf, String> {
    let wrong = |error: io::Error| format!("{folder}: {error}");
    let given = Path::new(folder);
    let there = given.ancestors().find(|place| place.exists()).unwrap_or(given);
    let real = there.canonicalize().map_err(wrong)?;
    let name = real.to_string_lossy();
    // Windows writes it like this so that it can be longer.
    let name = name
        .strip_prefix(r"\\?\UNC\")
        .map_or_else(|| name.strip_prefix(r"\\?\").unwrap_or(&name).to_owned(), |share| format!(r"\\{share}"));
    let is_same = match cfg!(windows) {
        true => Path::new(&name.to_lowercase()) == Path::new(&there.to_string_lossy().to_lowercase()),
        false => Path::new(&name) == there,
    };
    if !is_same {
        return Err(format!("{} leads to {name}. Use that path instead", there.display()));
    }
    if is_in_a_hub(&real) {
        return Err(format!("{folder} belongs to the hub itself and can't be accessed this way"));
    }
    if is_new {
        fs::create_dir_all(given).map_err(wrong)?;
    }
    // Somebody can also look through a single file.
    Ok(if real.is_file() { there.parent().unwrap_or(there).to_owned() } else { given.to_owned() })
}

/// Whether a hub keeps its data in this folder. It holds everybody's data and the keys to it, so the AI never gets in
/// there, whoever runs the hub and wherever it is.
pub fn is_of_a_hub(folder: &Path) -> bool {
    folder.join("secrets/identity").exists()
}

/// Whether a folder is in there, also if a link leads to it.
pub fn is_in_a_hub(folder: &Path) -> bool {
    folder.canonicalize().as_deref().unwrap_or(folder).ancestors().any(is_of_a_hub)
}

/// For changes. What git runs by itself is in its own folder, so writing there would be a way around the permission for
/// commands.
pub fn to_change(folder: &Path, path: &str) -> Result<PathBuf, String> {
    let place = inside(folder, path)?;
    if place.components().any(|part| is_gits(&part.as_os_str().to_string_lossy())) {
        return Err("Files in .git can only be changed with git commands".into());
    }
    if place.is_dir() {
        return Err(format!("{path} is a folder"));
    }
    Ok(place)
}

/// Windows knows a folder by other names too, such as `.git.` or `GIT~1`.
fn is_gits(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.split(':').next().unwrap_or_default().trim_end_matches(['.', ' ']);
    name == ".git" || name.strip_prefix("git~").is_some_and(|rest| rest.chars().all(|digit| digit.is_ascii_digit()))
}

/// Relative, and with the same slashes on every system.
pub fn name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// Everything but what .gitignore leaves out, git's own folder and hubs.
pub fn walk(place: &Path) -> WalkBuilder {
    let mut walk = WalkBuilder::new(place);
    walk.hidden(false)
        .require_git(false)
        .sort_by_file_path(Path::cmp)
        .filter_entry(|entry| entry.file_name() != ".git" && !is_made_by_tools(entry) && !is_of_a_hub(entry.path()));
    walk
}

/// The files and folders in a folder, those that were changed last first. Folders end with a slash.
pub fn names(folder: &Path) -> Vec<String> {
    const MOST: usize = 20_000;
    let entries = walk(folder).build().flatten().filter(|entry| entry.depth() > 0).take(MOST);
    let found = entries.map(|entry| {
        let end = if entry.path().is_dir() { "/" } else { "" };
        let changed = entry.metadata().ok().and_then(|about| about.modified().ok());
        (name(folder, entry.path()) + end, changed)
    });
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|(_, changed)| std::cmp::Reverse(*changed));
    found.into_iter().map(|(name, _)| name).collect()
}

/// Copies a file into a folder, unless it is in there already, and says what it is called there.
pub fn bring_in(folder: &Path, file: &Path) -> io::Result<String> {
    let (root, file) = (folder.canonicalize()?, file.canonicalize()?);
    if file.starts_with(&root) {
        return Ok(name(&root, &file) + if file.is_dir() { "/" } else { "" });
    }
    let (called, mut new) = free_name(&root, file.file_name().unwrap_or_default())?;
    io::copy(&mut fs::File::open(&file)?, &mut new)?;
    Ok(called)
}

/// A new file with this name in a folder, or with a similar one, so that nothing that is there already is lost.
pub fn free_name(folder: &Path, name: &OsStr) -> io::Result<(String, fs::File)> {
    for called in numbered(&name.to_string_lossy(), false) {
        match fs::File::create_new(folder.join(&called)) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            made => return made.map(|new| (called, new)),
        }
    }
    unreachable!("numbers never end")
}

/// Folders with a lot in them that programs make themselves. Somebody who does not know git has no .gitignore.
fn is_made_by_tools(entry: &ignore::DirEntry) -> bool {
    entry.depth() > 0
        && entry.file_type().is_some_and(|kind| kind.is_dir())
        && (matches!(entry.file_name().to_str(), Some("node_modules" | "__pycache__" | ".venv" | "venv"))
            || entry.path().join("CACHEDIR.TAG").exists())
}

#[cfg(test)]
mod tests {
    use super::{bring_in, is_gits, names};

    #[test]
    fn files_come_in_without_replacing_others() {
        let place = tempfile::tempdir().unwrap();
        let (folder, outside) = (place.path().join("folder"), place.path().join("list.csv"));
        std::fs::create_dir_all(folder.join("old")).unwrap();
        std::fs::write(&outside, "new").unwrap();
        std::fs::write(folder.join("list.csv"), "old").unwrap();
        assert_eq!(bring_in(&folder, &outside).unwrap(), "list (2).csv");
        assert_eq!(bring_in(&folder, &folder.join("list.csv")).unwrap(), "list.csv");
        assert_eq!(std::fs::read_to_string(folder.join("list.csv")).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(folder.join("list (2).csv")).unwrap(), "new");
        let mut names = names(&folder);
        names.sort();
        assert_eq!(names, ["list (2).csv", "list.csv", "old/"]);
    }

    #[test]
    fn git_has_many_names() {
        for name in [".git", ".GIT", ".git.", ".git ", "GIT~1", ".git::$INDEX_ALLOCATION"] {
            assert!(is_gits(name), "{name}");
        }
        for name in [".gitignore", ".github", "git", "git~a"] {
            assert!(!is_gits(name), "{name}");
        }
    }
}
