//! The source code of this hub, exactly as it was built, so that the assistant can look up how something works.
//!
//! [`pack`] puts it into the program while that is built, see `build.rs` of `hub-server`. So it always belongs to the
//! version that runs, also in a fork, and nothing about it has to be installed, updated or taken back.
//!
//! There is no index. [`Code::find`] goes through all of it each time, which takes a small computer a fraction of a second,
//! and that is once for a question. Between two of them, nothing of it is in memory.

mod find;
mod outline;
mod pack;

use std::path::PathBuf;

use anyhow::Context;

pub use find::{Finds, Found, Place};
pub use outline::Item;
pub use pack::{pack, places};

/// Where the source code is.
#[derive(Debug, Clone)]
pub enum Source {
    /// In the program.
    Packed(&'static [u8]),
    /// Still in the folder that it was built from, while somebody develops. Then it can be newer than the program.
    Folder(PathBuf),
}

/// All of it.
#[derive(Debug)]
pub struct Code {
    /// In the order of their paths.
    files: Vec<File>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// From the top folder, always with `/`.
    pub path: String,
    pub text: String,
}

/// What is in a folder.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub path: &'a str,
    /// How many files are in it, if it is a folder.
    pub files: Option<usize>,
    /// What it is for, as far as it says so itself.
    pub about: String,
}

impl Source {
    /// Reads all of it, which takes a moment.
    pub fn open(&self) -> anyhow::Result<Code> {
        let files = match self {
            Self::Packed(packed) => pack::unpack(packed).context("the source code can't be unpacked")?,
            Self::Folder(folder) => {
                pack::read(folder).with_context(|| format!("there is no source code in {}", folder.display()))?
            }
        };
        Ok(Code::new(files))
    }
}

impl Code {
    pub fn new(mut files: Vec<File>) -> Self {
        files.sort_by(|one, other| one.path.cmp(&other.path));
        Self { files }
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    pub fn file(&self, path: &str) -> Option<&File> {
        let at = self.files.binary_search_by(|file| file.path.as_str().cmp(path)).ok()?;
        Some(&self.files[at])
    }

    /// Whether there is a file or a folder with this path.
    pub fn has(&self, path: &str) -> bool {
        self.file(path).is_some() || self.below(path).next().is_some()
    }

    /// Every file in a folder and in those inside of it. The empty path is the top folder.
    fn below<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = &'a File> {
        self.files.iter().filter(move |file| is_below(&file.path, folder))
    }

    /// What is in a folder, without what is in the folders in it. Empty if there is no such folder.
    pub fn list<'a>(&'a self, folder: &'a str) -> Vec<Entry<'a>> {
        let begin = if folder.is_empty() { 0 } else { folder.len() + 1 };
        let mut entries: Vec<Entry<'a>> = Vec::new();
        for file in self.below(folder) {
            let Some(end) = file.path[begin..].find('/').map(|end| begin + end) else {
                entries.push(Entry { path: &file.path, files: None, about: file.about() });
                continue;
            };
            let path = &file.path[..end];
            match entries.last_mut().filter(|last| last.path == path) {
                Some(Entry { files: Some(count), .. }) => *count += 1,
                _ => entries.push(Entry { path, files: Some(1), about: self.about(path) }),
            }
        }
        entries
    }

    /// What a folder is for. A crate says so in its `Cargo.toml`.
    fn about(&self, folder: &str) -> String {
        let manifest = self.file(&format!("{folder}/Cargo.toml"));
        let line = manifest.and_then(|file| file.text.lines().find_map(|line| line.strip_prefix("description = \"")));
        line.map(|line| line.trim_end().trim_end_matches('"').to_owned()).unwrap_or_default()
    }
}

fn is_below(path: &str, folder: &str) -> bool {
    folder.is_empty() || path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

impl File {
    /// The first sentence that it says about itself. Empty if it says nothing.
    pub fn about(&self) -> String {
        let mut about = String::new();
        for line in self.text.lines().skip_while(|line| line.trim().is_empty()).take(6) {
            let Some(words) = said(line) else { break };
            if words.is_empty() && !about.is_empty() {
                break;
            }
            if !about.is_empty() {
                about.push(' ');
            }
            about.push_str(words);
            if let Some(end) = about.find(". ") {
                about.truncate(end);
                break;
            }
            // A heading is all there is to say.
            if about.ends_with('.') || line.starts_with('#') {
                break;
            }
        }
        about.trim_end_matches('.').to_owned()
    }

    /// What is where in it.
    pub fn outline(&self) -> Vec<Item<'_>> {
        outline::outline(&self.path, &self.text)
    }
}

/// The words of a line that is only a comment about the whole file.
fn said(line: &str) -> Option<&str> {
    let line = line.trim();
    let words = ["//!", "///", "//", "/**", "/*", "*", "--", "# ", "<!--"]
        .into_iter()
        .find_map(|mark| line.strip_prefix(mark))?;
    Some(words.trim().trim_end_matches("*/").trim_end_matches("-->").trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code() -> Code {
        let file = |path: &str, text: &str| File { path: path.into(), text: text.into() };
        Code::new(vec![
            file("docs/architecture.md", "# How it works\n\nAll of it."),
            file(
                "crates/hub-cakes/src/lib.rs",
                "//! Cakes, and who bakes\n//! them. More of\n//! this.\n\nfn bake() {}\n",
            ),
            file("crates/hub-cakes/src/oven.rs", "use std::fmt;\n"),
            file("crates/hub-cakes/Cargo.toml", "[package]\nname = \"hub-cakes\"\ndescription = \"Baking\"\n"),
            file("crates/hub-cakes-ui/src/lib.rs", "//! What people see of cakes.\n"),
            file("README.md", "# Private Home Hub\n"),
        ])
    }

    #[test]
    fn folders_say_what_is_in_them() {
        let code = code();
        let list = |folder: &str| -> Vec<(String, Option<usize>, String)> {
            code.list(folder).into_iter().map(|one| (one.path.to_owned(), one.files, one.about)).collect()
        };
        let entry = |path: &str, files, about: &str| (path.to_owned(), files, about.to_owned());
        assert_eq!(
            list(""),
            [entry("README.md", None, "Private Home Hub"), entry("crates", Some(4), ""), entry("docs", Some(1), ""),]
        );
        assert_eq!(
            list("crates"),
            [entry("crates/hub-cakes-ui", Some(1), ""), entry("crates/hub-cakes", Some(3), "Baking"),]
        );
        assert_eq!(
            list("crates/hub-cakes/src"),
            [
                entry("crates/hub-cakes/src/lib.rs", None, "Cakes, and who bakes them"),
                entry("crates/hub-cakes/src/oven.rs", None, ""),
            ]
        );
        assert!(list("crates/hub-cake").is_empty());
        assert!(code.has("crates/hub-cakes") && code.has("README.md") && !code.has("crates/hub-cake"));
    }
}
