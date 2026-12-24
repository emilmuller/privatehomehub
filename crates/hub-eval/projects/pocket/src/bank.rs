//! Who has how much, and the file it is kept in.

use std::{collections::BTreeMap, fs, path::PathBuf};

use crate::texts::Text;

pub struct Bank {
    file: PathBuf,
    /// In øre.
    children: BTreeMap<String, i64>,
}

impl Bank {
    pub fn open() -> Result<Self, Text> {
        let file = PathBuf::from(std::env::var_os("POCKET_FILE").unwrap_or_else(|| "pocket.txt".into()));
        let text = if file.exists() { fs::read_to_string(&file).map_err(|_| Text::Broken)? } else { String::new() };
        let mut children = BTreeMap::new();
        for line in text.lines() {
            let (amount, child) = line.split_once(' ').ok_or(Text::Broken)?;
            children.insert(child.to_owned(), amount.parse().map_err(|_| Text::Broken)?);
        }
        Ok(Self { file, children })
    }

    pub fn save(&self) -> Result<(), Text> {
        let lines: String = self.children.iter().map(|(child, amount)| format!("{amount} {child}\n")).collect();
        fs::write(&self.file, lines).map_err(|_| Text::Broken)
    }

    pub fn of(&self, child: &str) -> i64 {
        self.children.get(child).copied().unwrap_or(0)
    }

    /// Returns what the child has now.
    pub fn change(&mut self, child: &str, amount: i64) -> i64 {
        let has = self.children.entry(child.into()).or_default();
        *has += amount;
        *has
    }

    pub fn all(&self) -> impl Iterator<Item = (&str, i64)> {
        self.children.iter().map(|(child, amount)| (child.as_str(), *amount))
    }
}
