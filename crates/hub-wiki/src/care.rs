//! What is wrong with the pages as far as a program can tell. The keeper repairs it.

use std::collections::{BTreeSet, HashMap, HashSet};

use uuid::Uuid;

use crate::{
    Result, Wiki,
    mentions::Names,
    page::{self, Line, Sight, known_as},
    text::links,
};

/// Whoever looks something up reads the whole page, so a longer one should become several.
const LONG: usize = 120;

/// With no more pages than this, everybody finds each of them without a link.
const FEW: usize = 6;

impl Wiki {
    /// The names that pages link to and that no page has. They may belong to something else in the hub.
    pub async fn missing(&self, sight: Sight) -> Result<BTreeSet<String>> {
        let rows = self.rows().await?;
        let seen = self.seen(self.all_lines().await?, sight, false).await?;
        let named = seen.lines.iter().flat_map(|line| links(&line.text));
        Ok(named.filter(|name| !rows.iter().any(|page| page.is_called(name))).collect())
    }

    /// Each in one sentence. `known` are names of other things that a page may link to.
    pub async fn faults(&self, sight: Sight, known: &BTreeSet<String>) -> Result<Vec<String>> {
        let known: HashSet<String> = known.iter().map(|name| known_as(name)).collect();
        let mut rows = self.rows().await?;
        rows.sort_by(|a, b| a.known_as.cmp(&b.known_as));
        let seen = self.seen(self.all_lines().await?, sight, true).await?;
        let mut lines: HashMap<Uuid, Vec<&Line>> = HashMap::new();
        for line in &seen.lines {
            lines.entry(line.page).or_default().push(line);
        }
        let names = Names::new(rows.iter().map(|row| (row, row.id)));
        let mut linked: HashSet<Uuid> = HashSet::new();
        for lines in seen.lines.chunk_by(|one, next| one.page == next.page) {
            let named = names.in_lines(lines.iter().map(|line| &line.text[..])).into_iter().flatten().map(|to| to.to);
            let links: BTreeSet<String> = lines.iter().flat_map(|line| links(&line.text)).collect();
            let written = links.iter().filter_map(|name| page::named(&rows, name)).map(|page| page.id);
            linked.extend(named.chain(written).filter(|page| *page != lines[0].page));
        }

        let mut faults = Vec::new();
        for page in &rows {
            let Some(lines) = lines.get(&page.id) else { continue };
            let name = &page.cover.name;
            let is_missing =
                |link: &String| !known.contains(&known_as(link)) && !rows.iter().any(|page| page.is_called(link));
            let missing: BTreeSet<String> =
                lines.iter().flat_map(|line| links(&line.text)).filter(is_missing).collect();
            if !missing.is_empty() {
                let missing = missing.into_iter().collect::<Vec<_>>().join(", ");
                faults.push(format!("“{name}” links to a page that doesn't exist: {missing}"));
            }
            if !lines.iter().any(|line| line.about) {
                faults.push(format!("“{name}” has no summary"));
            }
            if !page.cover.always && !page.cover.is_instructions() && !linked.contains(&page.id) && rows.len() > FEW {
                faults.push(format!("No page links to “{name}”"));
            }
            if lines.len() > LONG {
                faults.push(format!("“{name}” is long, with {} lines. Split it into several pages", lines.len()));
            }
            for line in lines {
                let number = line.number;
                if let Some(other) = lines.iter().find(|other| Some(other.id) == line.against) {
                    faults.push(format!(
                        "On “{name}”, line {number} (“{}”) and line {} (“{}”) contradict each other",
                        line.text, other.number, other.text
                    ));
                }
                if line.cites.iter().any(|cite| seen.changed.contains(&(line.id, cite.source))) {
                    faults.push(format!("On “{name}”, the source of line {number} (“{}”) has changed", line.text));
                }
            }
        }
        Ok(faults)
    }
}
