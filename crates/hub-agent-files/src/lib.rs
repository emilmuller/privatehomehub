//! Reads the files that people write for AI assistants. Every assistant has its own names for them, and most say the same
//! things. Here they become the same few types:
//!
//! - [`rules`]: what somebody wants from whoever works in a folder: `AGENTS.md`, `CLAUDE.md`, the instructions of GitHub
//!   Copilot, and the rules of Cursor, Gemini and Windsurf. Some only apply to some files.
//! - [`skill`]: how to do one kind of work, see <https://agentskills.io>, and the commands and prompts that came before.
//! - [`servers`]: which MCP servers to use and how to reach them, whichever program the list was made for.
//! - [`plugin`]: a folder that brings several of these, see <https://agent-plugins.org>.
//!
//! Nothing here opens a file. Whoever has a folder, an archive or something downloaded shows it as [`Files`]. All of it was
//! written by others, so nothing that is wrong in there may stop the rest from being read.

mod front;
pub mod plugin;
pub mod rules;
pub mod servers;
pub mod skill;

use std::collections::BTreeMap;

/// A folder, wherever it is. Paths begin in it and have `/` between their parts, and the folder itself is empty.
pub trait Files {
    /// The text of a file. `None` if there is no such file, or if it is none of our business.
    fn read(&self, path: &str) -> Option<String>;

    /// Every file in a folder and in the folders in it, sorted.
    fn all_in(&self, folder: &str) -> Vec<String>;
}

/// What was in an archive.
impl Files for BTreeMap<String, Vec<u8>> {
    fn read(&self, path: &str) -> Option<String> {
        self.get(path).and_then(|bytes| String::from_utf8(bytes.clone()).ok())
    }

    fn all_in(&self, folder: &str) -> Vec<String> {
        let begin = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        self.keys().filter(|path| path.starts_with(&begin)).cloned().collect()
    }
}

/// A part of a folder, as if there were nothing around it.
pub struct Below<'a, F: ?Sized>(pub &'a F, pub &'a str);

impl<F: Files + ?Sized> Files for Below<'_, F> {
    fn read(&self, path: &str) -> Option<String> {
        self.0.read(&join(self.1, path)?)
    }

    fn all_in(&self, folder: &str) -> Vec<String> {
        let Some(whole) = join(self.1, folder) else { return Vec::new() };
        let begin = if self.1.is_empty() { String::new() } else { format!("{}/", self.1) };
        let all = self.0.all_in(&whole).into_iter();
        all.filter_map(|path| Some(path.strip_prefix(&begin)?.to_owned())).collect()
    }
}

/// Where a path leads that is written in a file of this folder. `None` if it leads out of everything.
pub(crate) fn join(folder: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in folder.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Something in a folder, by its name.
pub(crate) fn at(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

/// The folder that something is in.
pub(crate) fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The name of a file, without the folders before it.
pub(crate) fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

#[cfg(test)]
pub(crate) fn folder<const N: usize>(files: [(&str, &str); N]) -> BTreeMap<String, Vec<u8>> {
    files.into_iter().map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_never_leads_out() {
        assert_eq!(join("a/b", "../c.md").as_deref(), Some("a/c.md"));
        assert_eq!(join("a", "./b//c").as_deref(), Some("a/b/c"));
        assert_eq!(join("a", "../../c"), None);
        let all = folder([("a/b/c.md", "c"), ("ab.md", "x")]);
        assert_eq!(all.all_in("a"), ["a/b/c.md"]);
        let below = Below(&all, "a/b");
        assert_eq!((below.all_in("").as_slice(), below.read("c.md").as_deref()), (&["c.md".to_owned()][..], Some("c")));
    }
}
