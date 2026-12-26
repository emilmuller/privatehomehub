use std::collections::HashSet;

use hub_client::protocol::{numbered, split_name};
use hub_sync::place::fitting;

/// The names in one folder. Every one is there only once, also where capital letters make no difference.
#[derive(Default)]
pub struct Names(HashSet<String>);

impl Names {
    /// Nothing gets this name.
    pub fn reserve(&mut self, name: &str) {
        self.0.insert(name.to_lowercase());
    }

    pub fn file(&mut self, name: &str) -> String {
        self.free(name, false)
    }

    pub fn folder(&mut self, name: &str) -> String {
        self.free(name, true)
    }

    fn free(&mut self, name: &str, is_folder: bool) -> String {
        numbered(&plain(name), is_folder).find(|name| self.0.insert(name.to_lowercase())).expect("numbers never end")
    }
}

/// The name without what systems do not allow in one. Most of them stop at 255 letters, and the folders around it count
/// on Windows.
fn plain(name: &str) -> String {
    const LONGEST: usize = 100;
    let allowed = |c: char| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c };
    let name: String = name.trim().chars().map(allowed).collect();
    let (stem, ending) = split_name(&name, false);
    let ending = if ending.chars().count() > 10 { "" } else { ending };
    let stem = if ending.is_empty() { &name } else { stem };
    let stem: String = stem.chars().take(LONGEST).collect();
    fitting(&format!("{}{ending}", stem.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_works_everywhere_and_is_there_once() {
        let mut names = Names::default();
        assert_eq!(names.file("Trip: Oslo/Bergen?.md"), "Trip  Oslo Bergen.md");
        assert_eq!(names.file("trip  oslo bergen .MD"), "trip  oslo bergen (2).MD");
        assert_eq!(names.folder("Dr. Hill"), "Dr. Hill");
        assert_eq!(names.folder("Dr. Hill"), "Dr. Hill (2)");
        assert_eq!(names.file("CON.md"), "_CON.md");
        assert_eq!(names.file(&format!("{}.md", "a".repeat(300))).len(), 103);
        assert_eq!(names.file(""), "_");
    }
}
