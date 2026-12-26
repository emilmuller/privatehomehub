//! What this computer has told somebody already, so that it does not say the same again each time the app starts.

use std::{fs, io, path::PathBuf};

use gpui_kit::App;

use crate::own_folder;

/// What is older than this many others is not told again anyway.
const MOST: usize = 500;

/// The ids of things of one kind, the newest last.
pub struct Told {
    file: Option<PathBuf>,
    ids: Vec<String>,
}

impl Told {
    /// What whoever is signed in has been told. `kind` is the name of the file.
    pub fn of(kind: &str, cx: &App) -> Self {
        Self::in_file(own_folder(cx).map(|folder| folder.join("told").join(format!("{kind}.json"))))
    }

    fn in_file(file: Option<PathBuf>) -> Self {
        let read = || serde_json::from_slice(&fs::read(file.as_ref()?).ok()?).ok();
        Self { ids: read().unwrap_or_default(), file }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|other| other == id)
    }

    /// Remembers it, and says whether it is new.
    pub fn insert(&mut self, id: &str) -> bool {
        if self.contains(id) {
            return false;
        }
        self.ids.push(id.to_owned());
        self.ids.drain(..self.ids.len().saturating_sub(MOST));
        if let Err(error) = self.save() {
            tracing::warn!(%error, "what somebody has been told could not be saved");
        }
        true
    }

    fn save(&self) -> io::Result<()> {
        let file = self.file.as_ref().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(file))?;
        fs::write(file, serde_json::to_vec(&self.ids)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_hears_the_same_again_after_a_start() {
        let folder = std::env::temp_dir().join(format!("told-{}", uuid::Uuid::new_v4()));
        let file = || Some(folder.join("posts.json"));
        let mut told = Told::in_file(file());
        assert!(told.insert("one") && !told.insert("one"));
        let mut again = Told::in_file(file());
        assert!(!again.insert("one") && again.insert("two"));
        (0..MOST).for_each(|number| _ = again.insert(&number.to_string()));
        assert!(!again.contains("two") && Told::in_file(file()).contains("0"));
        fs::remove_dir_all(folder).unwrap();
    }
}
