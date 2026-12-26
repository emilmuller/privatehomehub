//! The folders of a wiki with the pages in them, as rows below each other.

use std::collections::{BTreeMap, HashSet};

use hub_client::protocol::wiki::WikiCard;
use hub_ui::search_key;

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
        card: &'a WikiCard,
        depth: usize,
    },
}

#[derive(Default)]
struct Folder<'a> {
    /// By how they are sorted, with the name as people wrote it.
    folders: BTreeMap<String, (String, Folder<'a>)>,
    pages: Vec<&'a WikiCard>,
}

/// Folders first, and everything by its name. What is in a folder that is `folded` is left out, unless it was closed a
/// moment ago.
pub fn rows<'a>(
    cards: impl IntoIterator<Item = &'a WikiCard>,
    folded: &HashSet<String>,
    just_closed: &dyn Fn(&str) -> bool,
) -> Vec<Row<'a>> {
    let mut root = Folder::default();
    for card in cards {
        let steps = card.folder.split('/').filter(|step| !step.is_empty());
        let folder = steps.fold(&mut root, |folder, step| {
            &mut folder.folders.entry(search_key(step)).or_insert_with(|| (step.into(), Folder::default())).1
        });
        folder.pages.push(card);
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
        self.pages.sort_by_cached_key(|card| search_key(&card.name));
        rows.extend(self.pages.into_iter().map(|card| Row::Page { card, depth }));
    }

    fn conflicts(&self) -> u32 {
        let below = self.folders.values().map(|(_, folder)| folder.conflicts());
        below.chain(self.pages.iter().map(|card| card.open)).sum()
    }
}

/// Every folder there is, also those that only have other folders in them.
pub fn folders<'a>(cards: impl IntoIterator<Item = &'a WikiCard>) -> Vec<String> {
    let all = rows(cards, &HashSet::new(), &|_| false).into_iter();
    all.filter_map(|row| if let Row::Folder { path, .. } = row { Some(path) } else { None }).collect()
}

/// Whether all of the words are somewhere in what is known about a page.
pub fn fits(card: &WikiCard, words: &str) -> bool {
    let all = search_key(&format!("{} {} {}", card.name, card.about, card.folder));
    search_key(words).split_whitespace().all(|word| all.contains(word))
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::Audience;
    use jiff::Timestamp;
    use uuid::Uuid;

    use super::*;

    fn card(folder: &str, name: &str) -> WikiCard {
        WikiCard {
            of: Audience::Home,
            id: Uuid::now_v7(),
            folder: folder.into(),
            name: name.into(),
            about: "What we know about it".into(),
            changed_at: Timestamp::UNIX_EPOCH,
            changed_by: None,
            always: false,
            applies_to: None,
            lines: 1,
            open: 0,
        }
    }

    fn drawn(rows: &[Row<'_>]) -> Vec<String> {
        let line = |row: &Row<'_>| match row {
            Row::Folder { name, depth, is_open, .. } => {
                format!("{}{name}{}", " ".repeat(*depth), if *is_open { "/" } else { "" })
            }
            Row::Page { card, depth } => format!("{}{}", " ".repeat(*depth), card.name),
        };
        rows.iter().map(line).collect()
    }

    #[test]
    fn pages_stand_in_their_folders() {
        let cards = [
            card("", "Wi-Fi"),
            card("House/Kitchen", "Dishwasher"),
            card("house", "Boiler"),
            card("Family", "Émilie"),
            card("Family", "Emma"),
            card("House", "Address"),
        ];
        let all = rows(&cards, &HashSet::new(), &|_| false);
        assert_eq!(
            drawn(&all),
            ["Family/", " Émilie", " Emma", "House/", " Kitchen/", "  Dishwasher", " Address", " Boiler", "Wi-Fi"]
        );
        let folded = HashSet::from(["House".to_owned()]);
        let shown = |just_closed: bool| drawn(&rows(&cards, &folded, &|_| just_closed));
        assert_eq!(shown(false), ["Family/", " Émilie", " Emma", "House", "Wi-Fi"]);
        assert_eq!(shown(true).len(), all.len());
        assert_eq!(folders(&cards), ["Family", "House", "House/Kitchen"]);

        // A folder says what waits for somebody in it, also deep down.
        let cards = cards.map(|card| WikiCard { open: u32::from(card.name.starts_with(['D', 'B'])), ..card });
        let in_folder = |row: &Row<'_>| if let Row::Folder { conflicts, .. } = row { Some(*conflicts) } else { None };
        let conflicts: Vec<u32> = rows(&cards, &folded, &|_| true).iter().filter_map(in_folder).collect();
        assert_eq!(conflicts, [0, 2, 1]);
        assert!(fits(&cards[3], "emilie know") && !fits(&cards[3], "emma"));
    }
}
