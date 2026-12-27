//! The folders of a wiki with the pages in them, as rows below each other.

use std::collections::{BTreeMap, HashSet};

use hub_protocol::{Audience, search::Found, wiki::WikiCard};
use hub_words::search_key;

use super::subjects::Subject;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row<'a> {
    /// `conflicts` are those on all the pages in it.
    Folder {
        path: String,
        name: String,
        depth: usize,
        is_open: bool,
        conflicts: u32,
    },
    Page {
        subject: &'a Subject,
        depth: usize,
    },
}

#[derive(Default)]
struct Folder<'a> {
    /// By how they are sorted, with the name as people wrote it.
    folders: BTreeMap<String, (String, Folder<'a>)>,
    pages: Vec<&'a Subject>,
}

/// Folders first, and everything by its name. What is in a folder that is `folded` is left out, unless it was closed a
/// moment ago.
pub fn rows<'a>(
    subjects: impl IntoIterator<Item = &'a Subject>,
    folded: &HashSet<String>,
    just_closed: &dyn Fn(&str) -> bool,
) -> Vec<Row<'a>> {
    let mut root = Folder::default();
    for subject in subjects {
        let steps = subject.main().folder.split('/').filter(|step| !step.is_empty());
        let folder = steps.fold(&mut root, |folder, step| {
            &mut folder.folders.entry(search_key(step)).or_insert_with(|| (step.into(), Folder::default())).1
        });
        folder.pages.push(subject);
    }
    let mut rows = Vec::new();
    root.put(&mut rows, "", 0, folded, just_closed);
    rows
}

impl<'a> Folder<'a> {
    fn put(
        mut self,
        rows: &mut Vec<Row<'a>>,
        above: &str,
        depth: usize,
        folded: &HashSet<String>,
        just_closed: &dyn Fn(&str) -> bool,
    ) {
        for (name, folder) in self.folders.into_values() {
            let path = if above.is_empty() { name.clone() } else { format!("{above}/{name}") };
            let is_open = !folded.contains(&path);
            let conflicts = folder.conflicts();
            rows.push(Row::Folder { path: path.clone(), name, depth, is_open, conflicts });
            if is_open || just_closed(&path) {
                folder.put(rows, &path, depth + 1, folded, just_closed);
            }
        }
        self.pages.sort_by_cached_key(|subject| search_key(&subject.main().name));
        rows.extend(self.pages.into_iter().map(|subject| Row::Page { subject, depth }));
    }

    fn conflicts(&self) -> u32 {
        let below = self.folders.values().map(|(_, folder)| folder.conflicts());
        below.chain(self.pages.iter().map(|subject| subject.open())).sum()
    }
}

/// Every folder there is, also those that only have other folders in them.
pub fn folders<'a>(subjects: impl IntoIterator<Item = &'a Subject>) -> Vec<String> {
    let all = rows(subjects, &HashSet::new(), &|_| false).into_iter();
    all.filter_map(|row| if let Row::Folder { path, .. } = row { Some(path) } else { None }).collect()
}

/// The pages of one wiki in a folder and in the folders below it. `with_parts` has those of their parts as well that fewer
/// people can see, if they are in there too.
pub fn inside(subjects: &[Subject], of: Audience, path: &str, with_parts: bool) -> Vec<WikiCard> {
    let folder = search_key(path);
    let is_in = |card: &WikiCard| {
        let there = search_key(&card.folder);
        there.strip_prefix(folder.as_str()).is_some_and(|below| below.is_empty() || below.starts_with('/'))
    };
    let own = subjects.iter().filter(|subject| subject.main().of == of && is_in(subject.main()));
    let parts = own.flat_map(|subject| subject.parts().take(if with_parts { usize::MAX } else { 1 }));
    parts.filter(|card| is_in(card)).cloned().collect()
}

/// Where something in `path` is once the folder that it is in, or one above that, has another name.
pub fn with_name(path: &str, folder: &str, name: &str) -> String {
    let at = folder.split('/').count() - 1;
    let parts = path.split('/').enumerate().map(|(depth, part)| if depth == at { name } else { part });
    parts.collect::<Vec<_>>().join("/")
}

/// What the last folder of a path is called.
pub fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// `House/Kitchen` the way people read it.
pub fn in_words(path: &str) -> String {
    path.replace('/', " / ")
}

/// The pages that `words` are looked for in, each with what it says about them. What is called so comes first, and then what
/// the hub has `found` somewhere on a page.
pub fn results<'a>(subjects: &'a [Subject], words: &str, found: &[Found]) -> Vec<(&'a Subject, String)> {
    let named = subjects.iter().filter_map(|subject| {
        let card = subject.parts().find(|card| fits(card, words))?;
        Some((subject, card.about.clone()))
    });
    let mut all: Vec<(&Subject, String)> = named.collect();
    for found in found {
        let id = found.part_id.unwrap_or(found.id);
        let is_it = |subject: &&Subject| subject.parts().any(|card| card.id == id);
        if let Some(subject) = subjects.iter().find(is_it)
            && all.iter().all(|(known, _)| *known != subject)
        {
            all.push((subject, found.text.clone()));
        }
    }
    all
}

/// Whether all of the words are somewhere in what is known about a page.
fn fits(card: &WikiCard, words: &str) -> bool {
    let all = search_key(&format!("{} {} {}", card.name, card.about, card.folder));
    search_key(words).split_whitespace().all(|word| all.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki::subjects::tests::card;

    fn drawn(rows: &[Row<'_>]) -> Vec<String> {
        let line = |row: &Row<'_>| match row {
            Row::Folder { name, depth, is_open, .. } => {
                format!("{}{name}{}", " ".repeat(*depth), if *is_open { "/" } else { "" })
            }
            Row::Page { subject, depth } => format!("{}{}", " ".repeat(*depth), subject.main().name),
        };
        rows.iter().map(line).collect()
    }

    #[test]
    fn pages_stand_in_their_folders() {
        let cards = [
            ("", "Wi-Fi"),
            ("House/Kitchen", "Dishwasher"),
            ("house", "Boiler"),
            ("Family", "Émilie"),
            ("Family", "Emma"),
            ("House", "Address"),
        ];
        let cards = cards.map(|(folder, name)| card(Audience::Home, folder, name));
        let subjects = |cards: &[WikiCard]| -> Vec<Subject> { cards.iter().cloned().map(Subject::alone).collect() };
        let pages = subjects(&cards);
        let all = rows(&pages, &HashSet::new(), &|_| false);
        assert_eq!(
            drawn(&all),
            ["Family/", " Émilie", " Emma", "House/", " Kitchen/", "  Dishwasher", " Address", " Boiler", "Wi-Fi"]
        );
        let folded = HashSet::from(["House".to_owned()]);
        let shown = |just_closed: bool| drawn(&rows(&pages, &folded, &|_| just_closed));
        assert_eq!(shown(false), ["Family/", " Émilie", " Emma", "House", "Wi-Fi"]);
        assert_eq!(shown(true).len(), all.len());
        assert_eq!(folders(&pages), ["Family", "House", "House/Kitchen"]);

        // A folder says what waits for somebody in it, also deep down.
        let cards = cards.map(|card| WikiCard { open: u32::from(card.name.starts_with(['D', 'B'])), ..card });
        let in_folder = |row: &Row<'_>| if let Row::Folder { conflicts, .. } = row { Some(*conflicts) } else { None };
        let conflicts: Vec<u32> = rows(&subjects(&cards), &folded, &|_| true).iter().filter_map(in_folder).collect();
        assert_eq!(conflicts, [0, 2, 1]);
        assert!(fits(&cards[3], "emilie know") && !fits(&cards[3], "emma"));
    }

    #[test]
    fn a_folder_with_another_name_keeps_what_is_around_it() {
        assert_eq!(with_name("House", "House", "Home"), "Home");
        assert_eq!(with_name("House/Garden/Trees", "House/Garden", "Outside"), "House/Outside/Trees");
        assert_eq!(with_name("house/Garden", "House", "Home"), "Home/Garden");
    }
}
