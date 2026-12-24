//! Where the AI may go in a folder.

use std::{
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
};

use ignore::WalkBuilder;

/// Where a path inside the folder really leads. Links that point out of the folder are not followed.
pub fn inside(folder: &Path, path: &str) -> Result<PathBuf, String> {
    let wrong = |error: std::io::Error| format!("{path}: {error}");
    let outside = || format!("{path} is outside of the folder the person has chosen");
    let root = folder.canonicalize().map_err(|error| format!("The folder cannot be opened: {error}"))?;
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
    if place.ancestors().any(is_of_a_hub) {
        return Err(format!("{path} belongs to the hub itself. Nobody can look in there this way"));
    }
    place.extend(missing.into_iter().rev());
    Ok(place)
}

/// Whether a hub keeps its data in this folder. It holds everybody's data and the keys to it, so the AI never gets in
/// there, whoever runs the hub and wherever it is.
pub fn is_of_a_hub(folder: &Path) -> bool {
    folder.join("secrets/identity").exists()
}

/// For changes. What git runs by itself is in its own folder, so writing there would be a way around the permission for
/// commands.
pub fn to_change(folder: &Path, path: &str) -> Result<PathBuf, String> {
    let place = inside(folder, path)?;
    if place.components().any(|part| is_gits(&part.as_os_str().to_string_lossy())) {
        return Err("Only git itself changes things in .git. Use its commands".into());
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

/// Folders with a lot in them that programs make themselves. Somebody who does not know git has no .gitignore.
fn is_made_by_tools(entry: &ignore::DirEntry) -> bool {
    entry.depth() > 0
        && entry.file_type().is_some_and(|kind| kind.is_dir())
        && (matches!(entry.file_name().to_str(), Some("node_modules" | "__pycache__" | ".venv" | "venv"))
            || entry.path().join("CACHEDIR.TAG").exists())
}

#[cfg(test)]
mod tests {
    use super::is_gits;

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
