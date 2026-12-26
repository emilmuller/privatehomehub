//! Files on the person's computer that aren't in the folder of a conversation. The tools for files reach them as well,
//! once the person has allowed the folder that they are in.
//!
//! The hub only goes by how a path is written. The computer looks where it really leads, and refuses a folder that is a
//! link to another one, so nobody gets to a place that nobody was asked about.

use hub_protocol::ai::Computer;
use serde_json::Value;

use super::{Failure, Request, Work, computer};

/// What a call reaches outside of the folder of its conversation.
#[derive(Debug, PartialEq, Eq)]
pub struct OtherFolder {
    /// The complete path.
    pub path: String,
    /// The folder that somebody has to allow for it.
    pub folder: String,
    /// The same, from the outside in, with all folders around it.
    around: Vec<String>,
    /// Keys and passwords may be in it, so somebody sees each file before the AI does.
    is_secret: bool,
    /// Half of the computer is in it.
    is_wide: bool,
}

/// None for everything in the folder of the conversation, and for tools that have nothing to do with it.
pub fn other_folder(place: &Computer, tool: &str, input: &Value) -> Option<OtherFolder> {
    let is_folder = match tool {
        "list_files" | "search_files" => true,
        "read_file" | "write_file" | "edit_file" => false,
        _ => return None,
    };
    let is_windows = place.platform == "windows";
    let here = Written::from(&place.folder, is_windows)?;
    let path = input["path"].as_str()?.trim();
    let there = match Written::from(path, is_windows) {
        Some(there) => there,
        None => here.and(path),
    };
    if there.is_in(&here) {
        return None;
    }
    let mut around: Vec<_> = (0..=there.parts.len()).map(|depth| there.up_to(depth)).collect();
    let path = there.up_to(there.parts.len());
    if !is_folder && around.len() > 1 {
        around.pop();
    }
    let folder = around.last()?.clone();
    let is_secret = there.parts.iter().any(|part| part.starts_with('.') || part.eq_ignore_ascii_case("AppData"));
    // Such as `/home/emil`, `C:\Users\Emil` and everything around them.
    Some(OtherFolder { path, folder, is_wide: around.len() <= 3, around, is_secret })
}

/// A complete path, by its parts.
struct Written {
    /// Such as `/`, `C:\` or `\\server\`.
    root: String,
    parts: Vec<String>,
    is_windows: bool,
}

impl Written {
    /// None for a path that begins in the folder of the conversation.
    fn from(path: &str, is_windows: bool) -> Option<Self> {
        let (root, rest) =
            if is_windows { on_windows(path)? } else { ("/".into(), path.strip_prefix('/')?.to_owned()) };
        let none = Self { root, parts: Vec::new(), is_windows };
        Some(none.and(&rest))
    }

    fn and(&self, path: &str) -> Self {
        let mut parts = self.parts.clone();
        for part in path.split(|letter| letter == '/' || letter == '\\' && self.is_windows) {
            match part {
                "" | "." => {}
                ".." => drop(parts.pop()),
                part => parts.push(part.to_owned()),
            }
        }
        Self { root: self.root.clone(), parts, is_windows: self.is_windows }
    }

    fn is_in(&self, folder: &Self) -> bool {
        let is_same = |one: &String, other: &String| match self.is_windows {
            true => one.to_lowercase() == other.to_lowercase(),
            false => one == other,
        };
        is_same(&self.root, &folder.root)
            && self.parts.len() >= folder.parts.len()
            && self.parts.iter().zip(&folder.parts).all(|(one, other)| is_same(one, other))
    }

    fn up_to(&self, depth: usize) -> String {
        let between = if self.is_windows { "\\" } else { "/" };
        format!("{}{}", self.root, self.parts[..depth].join(between))
    }
}

/// Windows writes the same path in several ways, and Git Bash has one of its own.
fn on_windows(path: &str) -> Option<(String, String)> {
    let path = path.replace('/', "\\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    let share = path.strip_prefix(r"UNC\").or_else(|| path.strip_prefix(r"\\"));
    if let Some((server, rest)) = share.and_then(|share| share.split_once('\\')) {
        return Some((format!(r"\\{server}\"), rest.to_owned()));
    }
    let drive = |letter: char| format!("{}:\\", letter.to_ascii_uppercase());
    let mut letters = path.chars();
    match (letters.next()?, letters.next()) {
        ('\\', Some(letter)) if letter.is_ascii_alphabetic() => {
            let rest = letters.as_str();
            (rest.is_empty() || rest.starts_with('\\')).then(|| (drive(letter), rest.to_owned()))
        }
        (letter, Some(':')) if letter.is_ascii_alphabetic() && letters.as_str().starts_with('\\') => {
            Some((drive(letter), letters.as_str().to_owned()))
        }
        _ => None,
    }
}

/// What somebody has to allow first, if they haven't yet. `details` say what a change does.
pub async fn permission(
    work: &Work,
    place: &Computer,
    there: OtherFolder,
    tool: &str,
    details: String,
) -> Result<Option<Request>, Failure> {
    let name = |path: &str| path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path).to_owned();
    let (file, folder) = (name(&there.path), name(&there.folder));
    let (what, changes) = match tool {
        "write_file" => (format!("Write {file} in “{folder}”"), true),
        "edit_file" => (format!("Edit {file} in “{folder}”"), true),
        "read_file" => (format!("Read {file} in “{folder}”"), false),
        "search_files" => (format!("Search “{folder}”"), false),
        _ => (format!("Look into “{folder}”"), false),
    };
    let sets_off = changes && computer::runs_by_itself(&there.path);
    let can_repeat = !there.is_secret && !sets_off;
    let can_always = can_repeat && !there.is_wide;
    let key = |kind: &str, folder: &str| computer::key(place, &format!("{kind}{folder}"));
    let (kind, enough): (_, &[&str]) = if changes { (CHANGE, &[CHANGE]) } else { (READ, &[READ, CHANGE]) };
    if can_repeat {
        // Whoever allows a folder allows what is in it, and changes only make sense to somebody who can read.
        for folder in &there.around {
            for kind in enough {
                if work.account.books.is_allowed(work.talk.shown.id, &key(kind, folder), can_always).await? {
                    return Ok(None);
                }
            }
        }
    }
    let here = if place.is_own { "the folder of this chat".into() } else { format!("“{}”", name(&place.folder)) };
    let details = if details.is_empty() { String::new() } else { format!("\n{details}") };
    Ok(Some(Request {
        keys: if can_repeat { vec![key(kind, &there.folder)] } else { vec![] },
        question: format!("{what} on {}? This is outside {here}.", place.name),
        details: format!("{}{details}", there.path),
        can_always,
        always: Some(if changes { format!("changes in “{folder}”") } else { format!("reading “{folder}”") }),
        ..Request::default()
    }))
}

/// How the key of a permission goes on after the place, and then with the folder.
pub const READ: &str = "read:";
pub const CHANGE: &str = "change:";

#[cfg(test)]
mod tests {
    use hub_protocol::ai::Freedom;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn found(platform: &str, folder: &str, tool: &str, path: &str) -> Option<(String, String)> {
        let place = Computer {
            device_id: Uuid::nil(),
            name: "Here".into(),
            platform: platform.into(),
            folder: folder.into(),
            freedom: Freedom::Files,
            is_own: false,
        };
        other_folder(&place, tool, &json!({ "path": path })).map(|there| (there.path, there.folder))
    }

    #[test]
    fn files_in_other_folders() {
        let both = |path: &str, folder: &str| Some((path.to_owned(), folder.to_owned()));
        let on_mac = |tool, path| found("macos", "/Users/emil/shop", tool, path);
        assert_eq!(on_mac("read_file", "src/main.rs"), None);
        assert_eq!(on_mac("read_file", "/Users/emil/shop/src/main.rs"), None);
        assert_eq!(on_mac("list_files", ""), None);
        assert_eq!(on_mac("run_command", "/Users/emil/x"), None);
        assert_eq!(on_mac("read_file", "../bills/may.csv"), both("/Users/emil/bills/may.csv", "/Users/emil/bills"));
        assert_eq!(on_mac("edit_file", "/Users/emil/shops/a"), both("/Users/emil/shops/a", "/Users/emil/shops"));
        assert_eq!(on_mac("list_files", "/Users/emil/bills/"), both("/Users/emil/bills", "/Users/emil/bills"));
        assert_eq!(on_mac("list_files", "/"), both("/", "/"));

        let on_windows = |tool, path| found("windows", r"C:\Users\Emil\shop", tool, path);
        assert_eq!(on_windows("read_file", r"c:/users/emil/Shop/a.txt"), None);
        assert_eq!(on_windows("read_file", r"\\?\C:\Users\Emil\shop\a.txt"), None);
        assert_eq!(on_windows("read_file", "/c/Users/Emil/shop/a.txt"), None);
        assert_eq!(on_windows("read_file", "/d/bills/may.csv"), both(r"D:\bills\may.csv", r"D:\bills"));
        assert_eq!(
            on_windows("read_file", r"..\bills\may.csv"),
            both(r"C:\Users\Emil\bills\may.csv", r"C:\Users\Emil\bills")
        );
        assert_eq!(on_windows("write_file", r"\\nas\all\may.csv"), both(r"\\nas\all\may.csv", r"\\nas\all"));
    }
}
