//! Reading and changing files in one folder.

use std::{
    ffi::OsString,
    fmt::Write,
    fs,
    path::{Component, Path, PathBuf},
};

use hub_client::protocol::ai::computer::{Edit, FileAt, FindIn, FolderAt, NewFile};
use ignore::{WalkBuilder, overrides::OverrideBuilder};
use regex::Regex;

use crate::{LONGEST_OUTPUT, Outcome};

const MOST_FILES: usize = 600;
const MOST_FINDS: usize = 200;
const LONGEST_LINE: usize = 600;
const LARGEST_FILE: u64 = 20 * 1024 * 1024;

/// Where a path inside the folder really leads. Links that point out of the folder are not followed.
fn inside(folder: &Path, path: &str) -> Result<PathBuf, String> {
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
fn to_change(folder: &Path, path: &str) -> Result<PathBuf, String> {
    let place = inside(folder, path)?;
    if place.components().any(|part| part.as_os_str().eq_ignore_ascii_case(".git")) {
        return Err("Only git itself changes things in .git. Use its commands".into());
    }
    Ok(place)
}

/// Relative, and with the same slashes on every system.
fn name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn walk(place: &Path) -> WalkBuilder {
    let mut walk = WalkBuilder::new(place);
    walk.hidden(false)
        .require_git(false)
        .sort_by_file_path(Path::cmp)
        .filter_entry(|entry| entry.file_name() != ".git" && !is_of_a_hub(entry.path()));
    walk
}

pub fn list(folder: &Path, input: &FolderAt) -> Outcome {
    let place = inside(folder, &input.path)?;
    let root = inside(folder, "")?;
    if !place.is_dir() {
        return Err(format!("{} is not a folder", input.path));
    }
    let mut lines = Vec::new();
    let mut more = 0;
    for entry in walk(&place).max_depth(Some(input.depth.unwrap_or(1).clamp(1, 20))).build().flatten().skip(1) {
        if lines.len() == MOST_FILES {
            more += 1;
            continue;
        }
        let name = name(&root, entry.path());
        lines.push(match entry.metadata() {
            Ok(about) if about.is_file() => format!("{name} ({} bytes)", about.len()),
            Ok(about) if about.is_dir() => format!("{name}/"),
            _ => name,
        });
    }
    if more > 0 {
        lines.push(format!("… and {more} more"));
    }
    Ok(if lines.is_empty() { "The folder is empty".into() } else { lines.join("\n") })
}

fn text(place: &Path, path: &str) -> Result<String, String> {
    let wrong = |error: std::io::Error| format!("{path}: {error}");
    let about = fs::metadata(place).map_err(wrong)?;
    if about.is_dir() {
        return Err(format!("{path} is a folder"));
    }
    if about.len() > LARGEST_FILE {
        return Err(format!("{path} is too large to read, it has {} bytes", about.len()));
    }
    let bytes = fs::read(place).map_err(wrong)?;
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return Err(format!("{path} is not a text"));
    }
    // Files that are not UTF-8 are readable at least, but writing them back would break them, see `edit`.
    Ok(String::from_utf8(bytes).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}

fn short(line: &str) -> String {
    match line.char_indices().nth(LONGEST_LINE) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.into(),
    }
}

pub fn read(folder: &Path, input: &FileAt) -> Outcome {
    let text = text(&inside(folder, &input.path)?, &input.path)?;
    let (from, count) = (input.from_line.unwrap_or(1).max(1), input.lines.unwrap_or(1000).max(1));
    let all = text.lines().count();
    let mut out = String::new();
    let mut last = from - 1;
    for (number, line) in text.lines().enumerate().skip(from - 1).take(count) {
        if out.len() > LONGEST_OUTPUT {
            break;
        }
        let _ = writeln!(out, "{}\t{}", number + 1, short(line));
        last = number + 1;
    }
    if all == 0 {
        return Ok("The file is empty".into());
    }
    if out.is_empty() {
        return Err(format!("The file has only {all} lines"));
    }
    if last < all {
        let _ = writeln!(out, "[{} more lines]", all - last);
    }
    Ok(out.trim_end().into())
}

pub fn search(folder: &Path, input: &FindIn) -> Outcome {
    let pattern = Regex::new(&input.pattern).map_err(|error| error.to_string())?;
    let (place, root) = (inside(folder, &input.path)?, inside(folder, "")?);
    let mut walk = walk(&place);
    if let Some(files) = input.files.as_deref().filter(|files| !files.is_empty()) {
        let mut only = OverrideBuilder::new(&root);
        only.add(files).map_err(|error| error.to_string())?;
        walk.overrides(only.build().map_err(|error| error.to_string())?);
    }
    let mut found = Vec::new();
    'files: for entry in walk.build().flatten() {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let name = name(&root, entry.path());
        let Ok(text) = text(entry.path(), &name) else { continue };
        for (number, line) in text.lines().enumerate().filter(|(_, line)| pattern.is_match(line)) {
            if found.len() == MOST_FINDS {
                found.push("… and more. Search for something narrower".into());
                break 'files;
            }
            found.push(format!("{name}:{}: {}", number + 1, short(line.trim())));
        }
    }
    Ok(if found.is_empty() { "Nothing was found".into() } else { found.join("\n") })
}

/// Puts the new text in place in one go, so that nothing is ever half written.
fn put(place: &Path, path: &str, text: &str) -> Result<(), String> {
    let wrong = |error: std::io::Error| format!("{path}: {error}");
    let name = place.file_name().ok_or_else(|| format!("{path} is not a file"))?.to_string_lossy().into_owned();
    let beside = place.with_file_name(format!(".{name}.homehub"));
    fs::write(&beside, text).map_err(wrong)?;
    if let Ok(about) = fs::metadata(place) {
        let _ = fs::set_permissions(&beside, about.permissions());
    }
    fs::rename(&beside, place).map_err(|error| {
        let _ = fs::remove_file(&beside);
        wrong(error)
    })
}

pub fn write(folder: &Path, input: &NewFile) -> Outcome {
    let place = to_change(folder, &input.path)?;
    if place.is_dir() {
        return Err(format!("{} is a folder", input.path));
    }
    let was_there = place.exists();
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", input.path))?;
    }
    put(&place, &input.path, &input.text)?;
    Ok(if was_there { "The file is replaced" } else { "The file is written" }.into())
}

pub fn edit(folder: &Path, input: &Edit) -> Outcome {
    let place = to_change(folder, &input.path)?;
    let bytes = fs::read(&place).map_err(|error| format!("{}: {error}", input.path))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} is not a text in UTF-8", input.path))?;
    // The AI does not see how lines end on Windows.
    let windows = |text: &str| text.replace("\r\n", "\n").replace('\n', "\r\n");
    let (old, new) = if !text.contains(&input.old) && text.contains("\r\n") {
        (windows(&input.old), windows(&input.new))
    } else {
        (input.old.clone(), input.new.clone())
    };
    match text.matches(&old).count() {
        _ if old.is_empty() => Err("The old text is empty".into()),
        0 => Err("The old text does not occur in the file. Read it again".into()),
        1 => {
            put(&place, &input.path, &text.replacen(&old, &new, 1))?;
            Ok("Changed".into())
        }
        count => Err(format!("The old text occurs {count} times. Include more of what is around it")),
    }
}
