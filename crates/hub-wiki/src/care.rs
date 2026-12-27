//! What is wrong with the pages as far as a program can tell. The keeper repairs it.

use std::collections::{BTreeSet, HashMap, HashSet};

use hub_protocol::wiki_data::live_values;
use uuid::Uuid;

use crate::{
    Result, Wiki,
    mentions::Names,
    page::{self, Line, Sight, known_as},
    text::{links, plain},
};

/// Whoever looks something up reads the whole page, so a longer one should become several.
const LONG: usize = 120;

/// With no more pages than this, everybody finds each of them without a link.
const FEW: usize = 6;

/// Fewer similar lines are easier to read as they are.
const SOME: usize = 3;

/// Lines of one page that say the same of different days, amounts or things, so that they are rows of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alike {
    pub page: Uuid,
    pub name: String,
    pub lines: Vec<u32>,
}

impl Wiki {
    /// Where a page has become a table. Only what the keeper wrote, because it changes nothing else, and nothing that somebody
    /// from outside says.
    pub async fn alike(&self, sight: Sight) -> Result<Vec<Alike>> {
        let rows = self.rows().await?;
        let mut seen = self.seen(self.all_lines().await?, sight, false).await?;
        let is_outside = |source: &Uuid| seen.sources.get(source).is_none_or(|source| source.outside);
        seen.lines.retain(|line| {
            !line.about
                && line.by_person.is_none()
                && !line.cites.is_empty()
                && !line.cites.iter().any(|cite| is_outside(&cite.source))
                && live_values(&line.text).is_empty()
        });
        let pages = seen.lines.chunk_by(|one, next| one.page == next.page).filter_map(|lines| {
            let page = rows.iter().find(|page| page.id == lines[0].page && !page.cover.is_instructions())?;
            let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
            let lines = similar(&texts)?.into_iter().map(|at| lines[at].number.cast_unsigned()).collect();
            Some(Alike { page: page.id, name: page.cover.name.clone(), lines })
        });
        Ok(pages.collect())
    }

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

/// The largest group of these lines that are alike, by their place.
fn similar(lines: &[&str]) -> Option<Vec<usize>> {
    let entries: Vec<(usize, bool, HashSet<String>)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(|letter: char| letter.is_ascii_digit()))
        .map(|(at, line)| {
            let words = plain(line).to_lowercase();
            let words = words.split(|letter: char| !letter.is_alphanumeric());
            let words = words.filter(|word| !word.is_empty() && !word.contains(|letter: char| letter.is_ascii_digit()));
            (at, line.trim_start().starts_with('|'), words.map(str::to_owned).collect())
        })
        .collect();
    let is_like = |one: &(usize, bool, HashSet<String>), other: &(usize, bool, HashSet<String>)| {
        let both = one.2.intersection(&other.2).count();
        // Rows of a table are alike whatever is in them. Of other lines, more than half of the words are the same.
        one.1 && other.1 || !one.1 && !other.1 && both > 0 && both * 5 >= one.2.len().min(other.2.len()) * 3
    };
    let groups = entries.iter().map(|one| entries.iter().filter(|other| is_like(one, other)).map(|(at, ..)| *at));
    let largest = groups.map(Iterator::collect::<Vec<_>>).rev().max_by_key(Vec::len)?;
    (largest.len() >= SOME).then_some(largest)
}

#[cfg(test)]
mod tests {
    use super::similar;

    #[test]
    fn entries_with_days_and_amounts_are_alike() {
        let boiler = [
            "- Wolf CGB-2, bought in 2019",
            "- Serviced on 14 October 2025 by Nils, 2,500 kr",
            "- Serviced on 2 November 2024 by Kari, 2,300 kr",
            "- The filter is changed every 6 months",
            "- Serviced on 30 October 2023 by Nils, 2,250 kr",
        ];
        assert_eq!(similar(&boiler), Some(vec![1, 2, 4]));
        assert_eq!(similar(&boiler[..4]), None);
        let table = ["| Day | Paid |", "| 3 May | 20 |", "| 4 June 2026 | 30 |", "| 7 | 40 |"];
        assert_eq!(similar(&table), Some(vec![1, 2, 3]));
        let emma =
            ["- Swims on Mondays at 17:30", "- Piano is on Tuesdays at 16", "- Born on 3 May 2015", "- Wears size 34"];
        assert_eq!(similar(&emma), None);
        assert_eq!(similar(&[]), None);
    }
}
