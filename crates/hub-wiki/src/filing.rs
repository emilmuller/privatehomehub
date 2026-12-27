//! The folders of a wiki, and the pages that nobody has put into one yet.
//!
//! Whoever writes a page does not have to think of a folder. The AI chooses one afterwards, see `filing` in `hub-agent`. Once a
//! person has put a page somewhere, it stays there.

use std::collections::{BTreeMap, HashSet};

use hub_index::Audience;
use tokio::sync::broadcast::{Receiver, error::RecvError};
use uuid::Uuid;

use crate::{
    Result, Wiki,
    edit::{Draft, Why, folder_of},
    page::{PageRow, Sight, is_the_end_of, known_as},
    text::plain,
};

/// The beginning of a page says what it is about.
const MOST_LINES: usize = 6;

/// A page that needs a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfiled {
    pub page: Uuid,
    pub version: u32,
    pub name: String,
    /// What someone finds there, and the first lines.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// With the names of the pages in each of them.
    pub all: BTreeMap<String, Vec<String>>,
    pub unfiled: Vec<Unfiled>,
}

impl Folders {
    /// The folder that is meant by these words, the way it is written already. One that is not there yet is a new one.
    pub fn meant(&self, words: &str) -> Option<String> {
        let folder = folder_of(words.trim().trim_matches(['“', '”', '"', '`', '*', '.', '/'])).ok()?;
        if folder.is_empty() {
            return None;
        }
        let steps = |folder: &str| folder.split('/').map(known_as).collect::<Vec<_>>();
        let same = self.all.keys().find(|there| steps(there) == steps(&folder));
        let mut ends_so = self.all.keys().filter(|there| is_the_end_of(there, &folder));
        let known = same.or_else(|| ends_so.next().filter(|_| ends_so.next().is_none()));
        Some(known.cloned().unwrap_or(folder))
    }
}

/// Tells when something on the pages of a wiki is different.
pub struct Changes {
    audience: Audience,
    heard: Receiver<Audience>,
}

impl Changes {
    pub async fn next(&mut self) {
        loop {
            match self.heard.recv().await {
                Ok(audience) if audience != self.audience => {}
                Ok(_) | Err(RecvError::Lagged(_)) => return,
                // The hub stops.
                Err(RecvError::Closed) => std::future::pending().await,
            }
        }
    }
}

impl Wiki {
    pub fn hear_changes(&self) -> Changes {
        Changes { audience: self.audience, heard: self.all.0.changed_pages.subscribe() }
    }

    /// What there is to know for choosing a folder for the pages that need one.
    pub async fn unfiled(&self, sight: Sight) -> Result<Folders> {
        let rows = self.rows().await?;
        if !rows.iter().any(|row| needs_folder(row, &rows)) {
            return Ok(Folders::default());
        }
        let by_hand = self.put_by_hand().await?;
        let mut lines = self.seen(self.all_lines().await?, sight, false).await?.lines;
        lines.retain(|line| !line.text.is_empty());
        let mut folders = Folders::default();
        for row in &rows {
            let mut on_it = lines.iter().filter(|line| line.page == row.id).map(|line| plain(&line.text)).peekable();
            // Nobody may hear of a page on which they see nothing.
            if on_it.peek().is_none() || row.cover.is_instructions() {
                continue;
            }
            let name = row.cover.name.clone();
            if needs_folder(row, &rows) && !by_hand.contains(&row.id) {
                let lines = on_it.take(MOST_LINES).collect();
                let version = row.version.cast_unsigned();
                folders.unfiled.push(Unfiled { page: row.id, version, name, lines });
            } else if !row.cover.folder.is_empty() {
                folders.all.entry(row.cover.folder.clone()).or_default().push(name);
            }
        }
        folders.unfiled.sort_by_cached_key(|page| known_as(&page.name));
        Ok(folders)
    }

    /// Puts a page into a folder that needs one. Says whether it is there now, because somebody can have moved it meanwhile.
    pub async fn put_into(&self, page: Uuid, folder: &str, private: bool) -> Result<bool> {
        let (rows, by_hand) = (self.rows().await?, self.put_by_hand().await?);
        let row = rows.iter().find(|row| row.id == page).filter(|row| needs_folder(row, &rows));
        let Some(row) = row.filter(|_| !by_hand.contains(&page)) else { return Ok(false) };
        let mut draft = Draft::of(&self.pool, page).await?;
        let mut cover = draft.page.cover.clone();
        if cover.folder != row.cover.folder {
            return Ok(false);
        }
        cover.folder = folder.into();
        draft.cover_with(cover).await?;
        let why = format!("Put into the folder “{}”", folder.replace('/', " / "));
        draft.finish(self, None, Why { says: &why, private, ..Why::default() }).await?;
        Ok(true)
    }

    /// The pages that are where they are, with or without a folder, because somebody has moved them there. That nobody chose a
    /// folder when they made a page says nothing.
    pub(crate) async fn put_by_hand(&self) -> Result<HashSet<Uuid>> {
        let query = "select page from (
                         select distinct on (page) page, by_person is not null and (former is not null or folder <> '') as by_hand
                         from (select page, version, folder, by_person,
                                      lag(folder) over (partition by page order by version) as former from edits) edit
                         where folder is distinct from former order by page, version desc
                     ) last_move where by_hand";
        Ok(sqlx::query_scalar(query).fetch_all(&self.pool).await?.into_iter().collect())
    }
}

/// Whether it stands in no folder, or alone in one that only repeats its name.
fn needs_folder(row: &PageRow, rows: &[PageRow]) -> bool {
    !row.cover.always && !row.cover.is_instructions() && (row.cover.folder.is_empty() || is_alone_in_its_own(row, rows))
}

fn is_alone_in_its_own(row: &PageRow, rows: &[PageRow]) -> bool {
    let folder = known_as(&row.cover.folder);
    let is_in_it = |other: &PageRow| {
        let there = known_as(&other.cover.folder);
        there.strip_prefix(&folder).is_some_and(|below| below.is_empty() || below.starts_with('/'))
    };
    repeats(&row.cover.folder, &row.cover.name) && !rows.iter().any(|other| other.id != row.id && is_in_it(other))
}

/// Whether a folder is called like the page that goes into it.
pub fn repeats(folder: &str, name: &str) -> bool {
    folder.rsplit('/').next().is_some_and(|last| known_as(last) == known_as(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_found_however_somebody_writes_it() {
        let all = ["House", "House/Kitchen", "Work/Travel", "Family/Travel"].map(|folder| (folder.into(), vec![]));
        let folders = Folders { all: all.into(), unfiled: Vec::new() };
        let meant = |words: &str| folders.meant(words);
        assert_eq!(meant("house").as_deref(), Some("House"));
        assert_eq!(meant("“Kitchen”.").as_deref(), Some("House/Kitchen"));
        assert_eq!(meant("Travel").as_deref(), Some("Travel"));
        assert_eq!(meant(" People / Friends/").as_deref(), Some("People/Friends"));
        assert_eq!(meant(" / "), None);
        assert!(repeats("Family/presents", "Presents") && !repeats("Family", "Presents"));
    }
}
