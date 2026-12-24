//! What is wrong with the pages as far as a program can tell. The keeper repairs it.

use std::collections::{BTreeSet, HashMap, HashSet};

use uuid::Uuid;

use crate::{
    Result, Wiki,
    page::{Line, Sight, known_as},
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
        let linked: HashSet<Uuid> = seen
            .lines
            .iter()
            .flat_map(|line| links(&line.text).into_iter().map(|name| (line.page, name)))
            .filter_map(|(from, name)| rows.iter().find(|page| page.id != from && page.is_called(&name)))
            .map(|page| page.id)
            .collect();

        let mut faults = Vec::new();
        for page in &rows {
            let Some(lines) = lines.get(&page.id) else { continue };
            let name = &page.name;
            let is_missing =
                |link: &String| !known.contains(&known_as(link)) && !rows.iter().any(|page| page.is_called(link));
            let missing: BTreeSet<String> =
                lines.iter().flat_map(|line| links(&line.text)).filter(is_missing).collect();
            if !missing.is_empty() {
                let missing = missing.into_iter().collect::<Vec<_>>().join(", ");
                faults.push(format!("“{name}” links to what does not exist: {missing}"));
            }
            if !lines.iter().any(|line| line.about) {
                faults.push(format!("“{name}” does not say what it is about"));
            }
            if !page.always && !linked.contains(&page.id) && rows.len() > FEW {
                faults.push(format!("No page links to “{name}”"));
            }
            if lines.len() > LONG {
                faults.push(format!("“{name}” is getting long, with {} lines. Make several pages of it", lines.len()));
            }
            for line in lines {
                let number = line.number;
                if let Some(other) = lines.iter().find(|other| Some(other.id) == line.against) {
                    faults.push(format!(
                        "On “{name}”, line {number} (“{}”) and line {} (“{}”) say different things",
                        line.text, other.number, other.text
                    ));
                }
                if line.cites.iter().any(|cite| seen.changed.contains(&(line.id, cite.source))) {
                    faults.push(format!(
                        "On “{name}”, line {number} (“{}”) rests on something that says something else by now",
                        line.text
                    ));
                }
            }
        }
        Ok(faults)
    }
}
