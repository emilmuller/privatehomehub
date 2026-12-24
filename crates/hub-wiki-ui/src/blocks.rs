//! Turns the lines of a page into the pieces that are drawn: a paragraph, a table, a list with what is under its items.
//!
//! Every line keeps its own place, because people change, move and settle single lines.

use std::collections::BTreeSet;

use hub_client::protocol::wiki::{WikiLine, WikiOf, WikiPage};
use uuid::Uuid;

/// Where a click in the text leads. The text has only the place of it in a list, see [`target`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A source, counted from 1.
    Source {
        number: u32,
        quote: String,
        changed: bool,
    },
    Page(WikiOf, Uuid),
    /// There is no page with this name yet.
    NewPage(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The numbers of its lines.
    pub lines: Vec<u32>,
    pub markdown: String,
    pub gap: bool,
    /// How large it is, for a heading.
    pub heading: Option<usize>,
}

/// What stands below each other on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Block(Block),
    /// Lines that say different things. One of them is right.
    Conflict(Vec<Block>),
}

const SCHEME: &str = "wiki:";

/// What a link in the text stands for. `None` for one that leads out of the app.
pub fn target<'a>(url: &str, targets: &'a [Target]) -> Option<&'a Target> {
    targets.get(url.strip_prefix(SCHEME)?.parse::<usize>().ok()?)
}

pub fn pieces(page: &WikiPage) -> (Vec<Piece>, Vec<Target>) {
    let mut targets = Vec::new();
    let conflicts = conflicts(&page.lines);
    let mut told: BTreeSet<u32> = BTreeSet::new();
    let mut pieces = Vec::new();
    let mut lines = page.lines.iter().enumerate().peekable();
    while let Some((at, line)) = lines.next() {
        if told.contains(&line.number) {
            continue;
        }
        if let Some(conflict) = conflicts.iter().find(|conflict| conflict.contains(&line.number)) {
            let sides = page.lines.iter().filter(|line| conflict.contains(&line.number));
            pieces.push(Piece::Conflict(sides.map(|line| block(&[line], page, &mut targets)).collect()));
            told.extend(conflict);
            continue;
        }
        let mut together = vec![line];
        let mut is_open = is_fence(line);
        while let Some((_, next)) = lines.next_if(|(_, next)| {
            let is_free = !conflicts.iter().any(|conflict| conflict.contains(&next.number));
            is_open || (is_free && !next.gap && goes_on(&page.lines[at], next))
        }) {
            is_open ^= is_fence(next);
            together.push(next);
        }
        pieces.push(Piece::Block(block(&together, page, &mut targets)));
    }
    (pieces, targets)
}

/// Lines that contradict each other, directly or through a third one.
fn conflicts(lines: &[WikiLine]) -> Vec<BTreeSet<u32>> {
    let mut all: Vec<BTreeSet<u32>> = Vec::new();
    for line in lines {
        let Some(against) = line.against.filter(|against| lines.iter().any(|line| line.number == *against)) else {
            continue;
        };
        let mut conflict = BTreeSet::from([line.number, against]);
        all.retain(|other| {
            let is_apart = other.is_disjoint(&conflict);
            if !is_apart {
                conflict.extend(other);
            }
            is_apart
        });
        all.push(conflict);
    }
    all
}

fn is_fence(line: &WikiLine) -> bool {
    line.text.trim_start().starts_with("```")
}

/// Whether a line belongs to what begins with `first`: another row of the table, or something under the item of a list.
fn goes_on(first: &WikiLine, next: &WikiLine) -> bool {
    let is_row = |line: &WikiLine| line.text.trim_start().starts_with('|');
    (is_row(first) && is_row(next)) || (is_item(&first.text) && next.text.starts_with([' ', '\t']))
}

fn is_item(text: &str) -> bool {
    let is_numbered = text.split_once(['.', ')']).is_some_and(|(number, rest)| {
        !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit()) && rest.starts_with(' ')
    });
    is_numbered || ["- ", "* ", "+ "].iter().any(|mark| text.starts_with(mark))
}

fn heading(text: &str) -> Option<usize> {
    let level = text.bytes().take_while(|letter| *letter == b'#').count();
    ((1..=6).contains(&level) && text[level..].starts_with(' ')).then_some(level)
}

fn block(lines: &[&WikiLine], page: &WikiPage, targets: &mut Vec<Target>) -> Block {
    let is_code = is_fence(lines[0]);
    let mut markdown = String::new();
    let mut later = String::new();
    for line in lines {
        let notes = notes(line, targets);
        if is_code {
            // Nothing in it is a link, and the sources stand under it.
            markdown += &line.text;
            later += &notes;
        } else {
            let text = with_links(&line.text, page, targets);
            // The last bar of a table stays the last.
            match text.strip_suffix('|').filter(|_| text.trim_start().starts_with('|') && !notes.is_empty()) {
                Some(row) => markdown += &format!("{}{notes} |", row.trim_end()),
                None => markdown += &format!("{text}{notes}"),
            }
        }
        markdown.push('\n');
    }
    if !later.is_empty() {
        markdown += &format!("\n{later}\n");
    }
    Block {
        lines: lines.iter().map(|line| line.number).collect(),
        markdown,
        gap: lines[0].gap,
        heading: heading(&lines[0].text),
    }
}

/// The numbers of the sources, small and raised.
fn notes(line: &WikiLine, targets: &mut Vec<Target>) -> String {
    let marks = line.sources.iter().map(|cite| {
        targets.push(Target::Source { number: cite.source, quote: cite.quote.clone(), changed: cite.changed });
        format!("[{}]({SCHEME}{})", cite.source, targets.len() - 1)
    });
    let marks: Vec<String> = marks.collect();
    if marks.is_empty() { marks.concat() } else { format!("<sup> {}</sup>", marks.join(" ")) }
}

/// `[[name]]` and `[[name|other words]]` as links.
fn with_links(text: &str, page: &WikiPage, targets: &mut Vec<Target>) -> String {
    let mut done = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        done += before;
        let Some((inside, after)) = after.split_once("]]") else {
            done += "[[";
            rest = after;
            continue;
        };
        let (name, words) = inside.split_once('|').unwrap_or((inside, inside));
        let (name, words) = (name.trim(), words.trim());
        rest = after;
        if name.is_empty() {
            continue;
        }
        let link = page.links.iter().find(|link| link.name == name);
        targets.push(link.map_or_else(|| Target::NewPage(name.into()), |link| Target::Page(link.of, link.page)));
        let words = words.replace('[', "\\[").replace(']', "\\]");
        done += &format!("[{words}]({SCHEME}{})", targets.len() - 1);
    }
    done + rest
}

/// The text of the page with one of its lines changed. Nothing takes the line away, and `after` puts new ones behind it.
/// Without a line, the new ones come first.
pub fn rewritten(page: &WikiPage, change: &Change) -> String {
    let mut text = String::new();
    let mut put = |line: &str, gap: bool| {
        if gap && !text.is_empty() {
            text.push('\n');
        }
        text += line;
        text.push('\n');
    };
    if let Change::Add { after: None, text } = change {
        put(text, false);
    }
    for line in &page.lines {
        match change {
            Change::Replace { line: number, with } if *number == line.number => match with {
                Some(with) => put(with, line.gap),
                None => continue,
            },
            _ => put(&line.with_notes(), line.gap),
        }
        if let Change::Add { after: Some(after), text } = change
            && *after == line.number
        {
            put(text, false);
        }
    }
    text
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Replace { line: u32, with: Option<String> },
    Add { after: Option<u32>, text: String },
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::wiki::{WikiCard, WikiCite, WikiLink};
    use jiff::Timestamp;

    use super::*;

    fn page(lines: &[(&str, &[u32], Option<u32>)]) -> WikiPage {
        let mut gap = false;
        let mut all = Vec::new();
        for (text, sources, against) in lines {
            if text.is_empty() {
                gap = true;
                continue;
            }
            let cite = |source: &u32| WikiCite { source: *source, quote: String::new(), changed: false };
            all.push(WikiLine {
                number: all.len() as u32 + 1,
                text: (*text).into(),
                gap: std::mem::take(&mut gap),
                by: None,
                at: Timestamp::UNIX_EPOCH,
                sources: sources.iter().map(cite).collect(),
                private: false,
                against: *against,
                check_on: None,
            });
        }
        WikiPage {
            card: WikiCard {
                of: WikiOf::Home,
                id: Uuid::nil(),
                folder: String::new(),
                name: "Emma".into(),
                about: String::new(),
                changed_at: Timestamp::UNIX_EPOCH,
                changed_by: None,
                always: false,
                lines: 0,
                open: 0,
            },
            version: 1,
            lines: all,
            sources: vec![],
            text: String::new(),
            links: vec![WikiLink { name: "Football".into(), of: WikiOf::Mine, page: Uuid::max() }],
            linked_from: vec![],
        }
    }

    fn texts(pieces: &[Piece]) -> Vec<String> {
        let text = |piece: &Piece| match piece {
            Piece::Block(block) => block.markdown.clone(),
            Piece::Conflict(sides) => {
                format!("!{}", sides.iter().map(|side| side.markdown.as_str()).collect::<Vec<_>>().join("or "))
            }
        };
        pieces.iter().map(text).collect()
    }

    #[test]
    fn lines_that_belong_together_are_one_block() {
        let page = page(&[
            ("## School", &[], None),
            ("Starts at 8 with [[Football|the club]] and [[Maths]]", &[1, 2], None),
            ("- one", &[], None),
            ("  - under it", &[1], None),
            ("- two", &[], None),
            ("", &[], None),
            ("| day | what |", &[], None),
            ("|---|---|", &[], None),
            ("| Monday | gym |", &[3], None),
            ("```", &[], None),
            ("[[not a link]]", &[2], None),
            ("```", &[], None),
        ]);
        let (pieces, targets) = pieces(&page);
        assert_eq!(
            texts(&pieces),
            [
                "## School\n",
                "Starts at 8 with [the club](wiki:2) and [Maths](wiki:3)<sup> [1](wiki:0) [2](wiki:1)</sup>\n",
                "- one\n  - under it<sup> [1](wiki:4)</sup>\n",
                "- two\n",
                "| day | what |\n|---|---|\n| Monday | gym<sup> [3](wiki:5)</sup> |\n",
                "```\n[[not a link]]\n```\n\n<sup> [2](wiki:6)</sup>\n",
            ]
        );
        assert_eq!(target("wiki:2", &targets), Some(&Target::Page(WikiOf::Mine, Uuid::max())));
        assert_eq!(target("wiki:3", &targets), Some(&Target::NewPage("Maths".into())));
        assert_eq!(target("https://example.com", &targets), None);
        let Piece::Block(table) = &pieces[4] else { panic!() };
        assert!(table.gap && table.lines == [6, 7, 8]);
    }

    #[test]
    fn what_contradicts_each_other_stands_together() {
        let page = page(&[
            ("The oven is from 2019", &[], None),
            ("The tap drips", &[], None),
            ("The oven is from 2020", &[], Some(1)),
            ("The oven is from 2021", &[], Some(3)),
            ("Something about a line that is gone", &[], Some(9)),
        ]);
        assert_eq!(
            texts(&pieces(&page).0),
            [
                "!The oven is from 2019\nor The oven is from 2020\nor The oven is from 2021\n",
                "The tap drips\n",
                "Something about a line that is gone\n"
            ]
        );
    }

    #[test]
    fn one_line_changes_and_the_others_stay() {
        let page = page(&[("One", &[1], None), ("", &[], None), ("Two", &[2, 1], None), ("Three", &[], None)]);
        let changed = |change| rewritten(&page, &change);
        assert_eq!(
            changed(Change::Replace { line: 2, with: Some("Zwei [^2]".into()) }),
            "One [^1]\n\nZwei [^2]\nThree\n"
        );
        assert_eq!(changed(Change::Replace { line: 2, with: None }), "One [^1]\nThree\n");
        assert_eq!(
            changed(Change::Add { after: Some(1), text: "More".into() }),
            "One [^1]\nMore\n\nTwo [^2][^1]\nThree\n"
        );
        assert!(changed(Change::Add { after: None, text: "First".into() }).starts_with("First\nOne [^1]\n"));
    }
}
