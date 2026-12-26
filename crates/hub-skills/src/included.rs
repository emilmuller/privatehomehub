//! Skills that come with the hub. People find, read and add them like all others, and the assistant doesn't know them
//! before that.

use std::sync::LazyLock;

use hub_agent_files::skill;
use hub_protocol::skills::Lead;

use crate::{
    Error, From,
    read::{self, Contents},
    unpack::Folder,
};

/// Everybody can see them there, and what has changed. The hub has them itself, so it works without the internet.
const HOME: &str = "https://github.com/emilmuller/privatehomehub/tree/main/crates/hub-skills/included";
const PUBLISHER: &str = "Private Home Hub";
/// By their folders.
const ALL: [(&str, &str); 1] = [("orchestrator", include_str!("../included/orchestrator/SKILL.md"))];

static LEADS: LazyLock<Vec<Lead>> = LazyLock::new(|| {
    let lead = |(folder, text): (&str, &str)| Lead {
        name: hub_connectors::words(folder),
        about: skill::read(text, folder).expect("a test reads this file").about,
        link: format!("{HOME}/{folder}"),
        publisher: PUBLISHER.into(),
        is_collection: false,
    };
    ALL.into_iter().map(lead).collect()
});

pub fn leads() -> &'static [Lead] {
    &LEADS
}

/// The one that this link leads to.
pub fn at(link: &str) -> Option<Result<(From, Contents), Error>> {
    let link = link.trim().trim_end_matches('/');
    let folder = link.strip_prefix(HOME)?.strip_prefix('/')?;
    let (_, text) = ALL.into_iter().find(|(name, _)| *name == folder)?;
    let files = Folder::from([(skill::FILE.to_owned(), text.as_bytes().to_vec())]);
    let from = From { link: Some(link.to_owned()), publisher: Some(PUBLISHER.into()), ..From::default() };
    Some(read::files(files).map(|contents| (from, contents)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn everything_in_the_folder_can_be_added() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("included");
        let there = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut there: Vec<String> = there.collect();
        there.sort();
        assert_eq!(there, ALL.map(|(folder, _)| folder));
        for lead in leads() {
            let (from, contents) = at(&format!("{}/", lead.link)).unwrap().unwrap();
            assert_eq!(from.link.as_ref(), Some(&lead.link));
            assert_eq!(contents.skills.len(), 1);
            let skill = &contents.skills[0];
            assert_eq!((&skill.about, skill.warnings.len()), (&lead.about, 0));
            assert!(skill.version.is_some(), "{} says which version it is", lead.name);
        }
        assert!(at("https://github.com/anthropics/skills").is_none());
    }
}
