//! Which files belong to the source code, and how they get into the program and out of it again.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, ensure};

use crate::File;

/// Folders, wherever they are. Tests are full of families that don't exist, and what others made is not how the hub works.
const LEFT_OUT: &[&str] = &["vendor", "node_modules", "target", "tests", "test", "testdata", "examples", "benches"];
/// How the tests in a file begin.
const TESTS: &str = "\n#[cfg(test)]\nmod tests {";
/// How the paths of what is only for developing begin: what the assistant is measured with, which must not tell it the
/// answers, a home with a family that doesn't exist, and what stands in for services in tests.
const ONLY_FOR_US: &[&str] = &["crates/hub-eval/", "crates/hub-test-home/", "crates/hub-pretend-"];
/// Endings of files that are data or somebody else's words, although they are text.
const DATA: &[&str] = &["lock", "json", "csv", "tab", "txt", "svg", "eml", "ics", "vcf", "xml", "map"];
/// Bytes of a file. Nobody writes more than that by hand, except for the documentation.
const LONGEST: usize = 1_000_000;

/// What has to be watched to notice when something about it changes.
pub fn places(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut places = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !is_left_out(&entry.file_name().to_string_lossy()) {
            places.push(entry.path());
        }
    }
    places.sort();
    Ok(places)
}

/// All source code below this folder. The higher the level, the smaller it gets and the longer it takes, up to 19.
pub fn pack(root: &Path, level: i32) -> anyhow::Result<Vec<u8>> {
    let mut files = read(root)?;
    // What is alike stands together, which makes it a little smaller.
    files.sort_by(|one, other| (ending(&one.path), &one.path).cmp(&(ending(&other.path), &other.path)));
    let mut plain = String::new();
    for File { path, text } in &files {
        plain += &format!("{} {path}\n", text.len());
    }
    plain.push('\n');
    files.iter().for_each(|file| plain.push_str(&file.text));
    let mut encoder = zstd::Encoder::new(Vec::new(), level)?;
    // It says how much there is, so that it is unpacked in one go.
    encoder.set_pledged_src_size(Some(plain.len() as u64))?;
    encoder.include_contentsize(true)?;
    encoder.long_distance_matching(true)?;
    encoder.window_log(WINDOW)?;
    io::copy(&mut plain.as_bytes(), &mut encoder)?;
    Ok(encoder.finish()?)
}

/// So far back it looks for what is the same, as a power of 2. Unpacking takes as much memory, and no more than what is
/// unpacked.
const WINDOW: u32 = 25;

pub(crate) fn unpack(packed: &[u8]) -> anyhow::Result<Vec<File>> {
    let mut decoder = zstd::Decoder::new(packed)?;
    decoder.window_log_max(WINDOW)?;
    let plain = io::read_to_string(decoder)?;
    let (head, mut texts) = plain.split_once("\n\n").context("it has no beginning")?;
    let mut files = Vec::new();
    for line in head.lines() {
        let (length, path) = line.split_once(' ').context("a file has no name")?;
        let (text, rest) = texts.split_at_checked(length.parse()?).context("a file is cut off")?;
        files.push(File { path: path.into(), text: text.into() });
        texts = rest;
    }
    ensure!(texts.is_empty(), "there is something left");
    Ok(files)
}

/// All source code below this folder, as it is there now.
pub(crate) fn read(root: &Path) -> anyhow::Result<Vec<File>> {
    let mut files = Vec::new();
    for path in paths(root)? {
        if !is_source(&path) {
            continue;
        }
        let bytes = match fs::read(root.join(&path)) {
            // Git still knows a file that somebody has just deleted.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            bytes => bytes.with_context(|| path.clone())?,
        };
        if bytes.len() > LONGEST || bytes.contains(&0) {
            continue;
        }
        if let Ok(text) = String::from_utf8(bytes) {
            let mut text = text.replace("\r\n", "\n");
            // They only come at the end, so every line has the number that it has in the file.
            if let Some(tests) = text.find(TESTS) {
                text.truncate(tests + 1);
            }
            files.push(File { path, text });
        }
    }
    ensure!(!files.is_empty(), "nothing is there");
    Ok(files)
}

/// What Git keeps, because something else could lie there that is nobody's business, such as a key. Whoever has the source
/// code without Git gets everything that looks like it.
fn paths(root: &Path) -> anyhow::Result<Vec<String>> {
    if root.join(".git").exists() {
        let git = Command::new("git").arg("-C").arg(root).args(["ls-files", "-z"]).output();
        if let Ok(output) = git
            && output.status.success()
            && !output.stdout.is_empty()
        {
            let names = String::from_utf8_lossy(&output.stdout);
            return Ok(names.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect());
        }
    }
    let mut paths = Vec::new();
    walk(root, "", &mut paths)?;
    Ok(paths)
}

fn walk(folder: &Path, name: &str, paths: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let own = entry.file_name().to_string_lossy().into_owned();
        let path = if name.is_empty() { own.clone() } else { format!("{name}/{own}") };
        // What a link leads to can be anywhere.
        let kind = entry.file_type()?;
        if kind.is_dir() && !is_left_out(&own) {
            walk(&entry.path(), &path, paths)?;
        } else if kind.is_file() {
            paths.push(path);
        }
    }
    Ok(())
}

/// Hidden ones are about the tools of whoever develops, except for how it is built.
fn is_left_out(folder: &str) -> bool {
    LEFT_OUT.contains(&folder) || folder.starts_with('.') && folder != ".github"
}

fn is_source(path: &str) -> bool {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    !name.starts_with('.')
        && name != "tests.rs"
        && !folders.split('/').any(is_left_out)
        && !ONLY_FOR_US.iter().any(|beginning| path.starts_with(beginning))
        && !ending(name).is_empty()
        && !DATA.contains(&ending(name))
}

fn ending(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or("", |(_, ending)| ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_out_as_it_went_in() {
        let folder = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &[u8]| {
            let path = folder.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("README.md", "# Smørbrød\n\nWith a line\r\nof Windows.".as_bytes());
        write("crates/cakes/src/lib.rs", b"fn bake() {}\n\n#[cfg(test)]\nmod tests {\n    fn eat() {}\n}\n");
        write("crates/cakes/src/empty.rs", b"");
        write("crates/cakes/tests/cakes.rs", b"fn family() {}\n");
        write("crates/cakes/src/cake.bin", b"\0\x01");
        write("crates/cakes/src/broken.rs", b"\xff\xfe");
        write("crates/cakes/src/recipes.json", b"{}");
        write("crates/hub-eval/src/answers.rs", b"// 42\n");
        write("target/debug/build.rs", b"fn built() {}\n");
        write(".env", b"KEY=secret");
        write("key.txt", b"secret");
        write(".git/config.md", b"secret");

        let files = unpack(&pack(folder.path(), 3).unwrap()).unwrap();
        let mut files: Vec<_> = files.iter().map(|file| (file.path.as_str(), file.text.as_str())).collect();
        files.sort_unstable();
        assert_eq!(
            files,
            [
                ("README.md", "# Smørbrød\n\nWith a line\nof Windows."),
                ("crates/cakes/src/empty.rs", ""),
                ("crates/cakes/src/lib.rs", "fn bake() {}\n\n"),
            ]
        );
        let places = places(folder.path()).unwrap();
        let names: Vec<_> = places.iter().map(|place| place.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["README.md", "crates", "key.txt"]);
    }

    #[test]
    fn half_of_it_is_nothing() {
        let packed = zstd::encode_all(&b"20 a.rs\n\nfn a() {}"[..], 1).unwrap();
        assert!(unpack(&packed).is_err());
        assert!(unpack(b"nothing").is_err());
    }
}
