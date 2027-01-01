//! Turns the lines of a page into the pieces that are drawn: a paragraph, a table, a list with what is under its items.
//!
//! Every line keeps its own place, because people change, move and settle single lines.

pub mod detail;
pub mod edits;
pub mod subjects;
pub mod tree;
pub mod writing;

use std::collections::BTreeSet;

use hub_protocol::{
    Audience,
    wiki::{LinePart, WikiLine, WikiMemo, WikiPage, WikiValueNow},
    wiki_data::{LiveBlock, fence},
};
use hub_words::{Region, capital};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    paper::Sheet,
    wiki_sources::{details, short, title},
};

/// Where a click in the text leads. The text has only the place of it in a list, see [`target`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A source of the page, counted from 1. Whoever reads the page may see another number, see
    /// [`crate::wiki_sources::numbers`].
    Source {
        number: u32,
        quote: String,
        changed: bool,
    },
    Page(Audience, Uuid),
    /// There is no page with this name yet.
    NewPage(String),
    /// Something from the databases.
    Value {
        asks: String,
        /// Why it cannot be shown.
        problem: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The numbers of its lines.
    pub lines: Vec<u32>,
    pub markdown: String,
    pub gap: bool,
    /// How large it is, for a heading.
    pub heading: Option<usize>,
    /// The text of its line if that shows data. It has no words then.
    pub data: Option<String>,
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

/// The picture that a line shows, if that is all it does: its words, and how the page names it.
pub fn picture(line: &str) -> Option<(&str, &str)> {
    let (words, path) = line.trim().strip_prefix("![")?.strip_suffix(')')?.split_once("](")?;
    (!words.contains('[') && !path.contains(['(', ')', ' '])).then_some((words, path))
}

/// The file of the page that a link in its text names by the path, as in a `SKILL.md`.
pub fn linked_file<'a>(page: &'a WikiPage, url: &str) -> Option<&'a str> {
    let path = url.split('#').next()?.trim_start_matches("./").replace("%20", " ");
    page.files.iter().map(|file| file.path.as_str()).find(|known| *known == path)
}

/// A page while it is taken apart.
struct Work<'a> {
    page: &'a WikiPage,
    /// What each of its sources is called for whoever reads it. Nothing if the page [`speaks_for_itself`].
    numbers: Option<&'a [u32]>,
    targets: Vec<Target>,
}

/// `numbers` are those of [`crate::wiki_sources::numbers`].
pub fn pieces(page: &WikiPage, numbers: &[u32]) -> (Vec<Piece>, Vec<Target>) {
    take_apart(page, (!speaks_for_itself(page)).then_some(numbers))
}

/// Whether a number at every line would say nothing, because the page rests only on whoever wrote it. That is so if one
/// person did, and always on a page for the assistant, since what somebody wants is nothing to look up.
fn speaks_for_itself(page: &WikiPage) -> bool {
    page.sources.first().is_some_and(|first| {
        let is_known = |by: &Option<String>| page.card.tells_the_assistant() || *by == first.by;
        page.sources.iter().all(|source| source.kind == "hand" && is_known(&source.by))
    })
}

/// Pages about the same thing, the first of which gives them their name. Nobody can follow a source on paper, so only
/// what is written is there. Data that the app draws is left out, and so is a heading that has nothing else below it.
pub fn on_paper(pages: &[WikiPage]) -> Sheet {
    let mut text = String::new();
    for page in pages {
        let mut was_item = false;
        let blocks = take_apart(page, None).0.into_iter().flat_map(|piece| match piece {
            Piece::Block(block) => vec![block],
            Piece::Conflict(sides) => sides,
        });
        let mut blocks = blocks.peekable();
        while let Some(block) = blocks.next() {
            let had_data = std::iter::from_fn(|| blocks.next_if(|next| next.data.is_some())).count() > 0;
            let is_over = blocks.peek().is_none_or(|next| next.heading.is_some_and(|size| Some(size) <= block.heading));
            if block.data.is_some() || block.heading.is_some() && had_data && is_over {
                continue;
            }
            let is_item = is_item(&block.markdown);
            text += if text.is_empty() {
                ""
            } else if was_item && is_item && !block.gap {
                "\n"
            } else {
                "\n\n"
            };
            text += block.markdown.trim_end();
            was_item = is_item;
        }
    }
    Sheet::markdown(pages.first().map_or("", |page| &page.card.name), &text).titled()
}

fn take_apart(page: &WikiPage, numbers: Option<&[u32]>) -> (Vec<Piece>, Vec<Target>) {
    let mut work = Work { page, numbers, targets: Vec::new() };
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
            pieces.push(Piece::Conflict(sides.map(|line| work.side(line)).collect()));
            told.extend(conflict);
            continue;
        }
        let mut together = vec![line];
        while let Some((_, next)) = lines.next_if(|(_, next)| {
            let is_free = !conflicts.iter().any(|conflict| conflict.contains(&next.number));
            is_free && goes_on(&page.lines[at], next)
        }) {
            together.push(next);
        }
        pieces.push(Piece::Block(work.block(&together)));
    }
    (pieces, work.targets)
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

/// Whether a line belongs to what begins with `first`: another row of the table, or something under the item of a list.
fn goes_on(first: &WikiLine, next: &WikiLine) -> bool {
    let is_row = |line: &WikiLine| line.text.trim_start().starts_with('|');
    (is_row(first) && is_row(next) && !next.gap) || (is_item(&first.text) && next.text.starts_with([' ', '\t']))
}

fn is_item(text: &str) -> bool {
    let is_numbered = text.split_once(['.', ')']).is_some_and(|(number, rest)| {
        !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit()) && rest.starts_with(' ')
    });
    is_numbered || ["- ", "* ", "+ "].iter().any(|mark| text.starts_with(mark))
}

/// What makes a line an item of a list, something to tick, a heading or a quote, and its words without that.
pub fn mark(text: &str) -> (&str, &str) {
    let inside = text.trim_start();
    let rest = match heading(inside) {
        Some(level) => &inside[level..],
        None if is_item(inside) => {
            let words = inside.split_once(' ').map_or("", |(_, words)| words).trim_start();
            let is_box = words.get(..4).is_some_and(|start| ["[ ] ", "[x] ", "[X] "].contains(&start));
            if is_box { &words[4..] } else { words }
        }
        None => inside.strip_prefix("> ").unwrap_or(text),
    };
    text.split_at(text.len() - rest.trim_start().len())
}

/// How a new line behind this one begins, so that it goes on with the list that is there.
pub fn next_mark(page: &WikiPage, after: Option<u32>) -> String {
    let mut lines = page.lines.iter().skip_while(|line| after.is_some_and(|after| line.number != after));
    let before = after.and_then(|_| lines.next());
    // Right below a heading it is the line after it that tells.
    let like = match before {
        Some(before) if heading(&before.text).is_some() => match lines.next() {
            Some(next) if is_item(next.text.trim_start()) => mark(&next.text).0,
            _ => "- ",
        },
        Some(before) if is_item(before.text.trim_start()) => mark(&before.text).0,
        _ => "",
    };
    like.replace("[x]", "[ ]").replace("[X]", "[ ]")
}

pub fn heading(text: &str) -> Option<usize> {
    let level = text.bytes().take_while(|letter| *letter == b'#').count();
    ((1..=6).contains(&level) && text[level..].starts_with(' ')).then_some(level)
}

impl Work<'_> {
    fn block(&mut self, lines: &[&WikiLine]) -> Block {
        let is_code = fence(&lines[0].text).is_some();
        let data = LiveBlock::read(&lines[0].text).map(|_| lines[0].text.clone());
        // Its rows say where they are from.
        let lines_to_read = if data.is_some() { &[] } else { lines };
        let mut markdown = String::new();
        let mut later = String::new();
        for (at, line) in lines_to_read.iter().enumerate() {
            let notes = self.notes(line);
            if at > 0 && line.gap {
                // A paragraph of its own under the item of a list.
                markdown.push('\n');
            }
            if is_code {
                // Nothing in it is a link, and the sources stand under it.
                markdown += &line.text;
                later += &notes;
            } else {
                let text = self.with_links(line);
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
            data,
        }
    }

    /// One of the lines that contradict each other. It stands on its own, so it is no item of a list.
    fn side(&mut self, line: &WikiLine) -> Block {
        let mut side = self.block(&[line]);
        if let Some(text) = ["- ", "* ", "+ "].iter().find_map(|mark| side.markdown.strip_prefix(mark))
            && !text.starts_with("[ ]")
            && !text.starts_with("[x]")
        {
            side.markdown = text.to_owned();
        }
        side
    }

    /// The numbers of the sources, small and raised.
    fn notes(&mut self, line: &WikiLine) -> String {
        let Some(numbers) = self.numbers else { return String::new() };
        // Such as the rule of a table, which would be none any more. And a picture says itself what it shows.
        if !line.text.contains(char::is_alphanumeric) || picture(&line.text).is_some() {
            return String::new();
        }
        let mut shown = Vec::new();
        let mut marks = Vec::new();
        for cite in &line.sources {
            let at = (cite.source as usize).checked_sub(1);
            let number = at.and_then(|at| numbers.get(at)).copied().unwrap_or(cite.source);
            if shown.contains(&number) {
                continue;
            }
            shown.push(number);
            marks.push(format!("[{number}]({SCHEME}{})", self.targets.len()));
            let (quote, changed) = (cite.quote.clone(), cite.changed);
            self.targets.push(Target::Source { number: cite.source, quote, changed });
        }
        // They stay on the line of the last word.
        if marks.is_empty() { String::new() } else { format!("<sup>\u{a0}{}</sup>", marks.join("\u{a0}")) }
    }

    /// The line with everything that leads to another page as a link.
    fn with_links(&mut self, line: &WikiLine) -> String {
        let mut done = String::new();
        for part in self.page.parts(line) {
            match part {
                LinePart::Text(text) => done += text,
                LinePart::Value { asks, is } => {
                    let (words, problem) = match is {
                        Some(WikiValueNow::Text(now)) => (now.as_str(), None),
                        Some(WikiValueNow::Problem(problem)) => ("(error)", Some(problem.clone())),
                        None => ("…", None),
                    };
                    done += &format!("[{}]({SCHEME}{})", as_words(words), self.targets.len());
                    self.targets.push(Target::Value { asks: asks.into(), problem });
                }
                LinePart::Link { name, words, to } => {
                    let words = words.replace('[', "\\[").replace(']', "\\]");
                    done += &format!("[{words}]({SCHEME}{})", self.targets.len());
                    self.targets
                        .push(to.map_or_else(|| Target::NewPage(name.into()), |(of, page)| Target::Page(of, page)));
                }
            }
        }
        done
    }
}

/// These words the way they are written in Markdown, where none of them is a sign.
fn as_words(words: &str) -> String {
    let is_sign = |letter: char| letter.is_ascii_punctuation() && !matches!(letter, '.' | ',' | ':' | ';' | '%' | '/');
    let mut written = String::with_capacity(words.len());
    for letter in words.chars().map(|letter| if letter == '\n' { ' ' } else { letter }) {
        written.extend(is_sign(letter).then_some('\\'));
        written.push(letter);
    }
    written
}

/// The text of the page with one of its lines changed. Nothing takes the line away, and `after` puts new ones behind it.
/// Without a line, the new ones come first.
pub fn rewritten(page: &WikiPage, change: &Change) -> String {
    let mut text = String::new();
    let mut put = |line: &str, gap: bool| put(&mut text, line, gap);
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
            // Without a gap, words would go on with the list or the table above.
            put(text, mark(text).0.is_empty());
        }
    }
    text
}

fn put(text: &mut String, line: &str, gap: bool) {
    if gap && !text.is_empty() {
        text.push('\n');
    }
    *text += line;
    text.push('\n');
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Replace { line: u32, with: Option<String> },
    Add { after: Option<u32>, text: String },
}

/// Who changed something, and when. Nobody means that the assistant did.
pub fn edited(by: Option<&str>, at: Timestamp, now: &ZonedDateTime, region: &Region) -> String {
    match by {
        Some(by) => format!("Edited by {by} {}", region.ago(at, now)),
        None => format!("Updated automatically {}", region.ago(at, now)),
    }
}

/// What a line rests on, in short. That is what tells somebody which of two is right.
pub fn known_from(page: &WikiPage, line: &WikiLine, now: &ZonedDateTime, region: &Region) -> String {
    match line.sources.first().and_then(|cite| writing::source(page, cite.source)) {
        Some(source) => format!("{} · {}", title(source), details(source, now.time_zone())),
        None => edited(line.by.as_deref(), line.at, now, region),
    }
}

/// Who said what the assistant remembers, when, and what became of it.
pub fn memory(memo: &WikiMemo, now: &ZonedDateTime, region: &Region) -> String {
    let mut about: Vec<String> = memo.by.iter().cloned().collect();
    about.push(region.ago(memo.at, now));
    if memo.outside {
        about.push("From outside your home".into());
    }
    if memo.private {
        about.push("Not used in shared chats".into());
    }
    about.extend(used_in(memo));
    capital(&about.join(" · "))
}

/// The pages and tables that rest on it.
pub fn used_in(memo: &WikiMemo) -> Option<String> {
    (!memo.pages.is_empty()).then(|| format!("Used in {}", memo.pages.join(", ")))
}

/// The words that it was taken from, if they are others.
pub fn quote(memo: &WikiMemo) -> Option<String> {
    (!memo.quote.is_empty() && memo.quote != memo.text).then(|| format!("“{}”", short(&memo.quote)))
}

/// `[[name]]` and `[[name|words]]` as emphasised words.
pub fn plain_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        out.push_str(before);
        let Some((link, more)) = after.split_once("]]") else {
            out.push_str("[[");
            rest = after;
            continue;
        };
        out.push_str(&format!("**{}**", link.rsplit('|').next().unwrap_or(link).trim()));
        rest = more;
    }
    out + rest
}

#[cfg(test)]
pub(crate) mod tests {
    use hub_protocol::wiki::{WikiCard, WikiCite, WikiFile, WikiLink, WikiMention, WikiValue};
    use jiff::Timestamp;

    use super::*;

    pub fn page(lines: &[(&str, &[u32], Option<u32>)]) -> WikiPage {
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
                mentions: vec![],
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
                of: Audience::Home,
                id: Uuid::nil(),
                folder: String::new(),
                name: "Emma".into(),
                about: String::new(),
                changed_at: Timestamp::UNIX_EPOCH,
                changed_by: None,
                always: false,
                applies_to: None,
                lines: 0,
                open: 0,
            },
            version: 1,
            lines: all,
            sources: vec![],
            text: String::new(),
            links: vec![WikiLink { name: "Football".into(), of: Audience::Private, page: Uuid::max() }],
            linked_from: vec![],
            files: vec![],
            origin: None,
            values: vec![],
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
    fn a_page_goes_on_paper_without_its_sources() {
        let recipe = page(&[
            ("Makes *twelve*.", &[1], None),
            ("", &[], None),
            ("## You need", &[], None),
            ("- milk", &[1], None),
            ("- flour", &[2], None),
            // The app draws this, so there would be nothing below it.
            ("## How often", &[], None),
            ("```live\nselect day from meals\n```", &[], None),
        ]);
        let paper = on_paper(&[recipe]).page();
        assert!(!paper.contains("How often") && !paper.contains("select day"), "{paper}");
        let body = "<p>Makes <em>twelve</em>.</p>\n<h2>You need</h2>\n<ul>\n<li>milk</li>\n<li>flour</li>\n</ul>";
        assert!(paper.contains(body), "{paper}");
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
            ("  More about it", &[], None),
            ("", &[], None),
            ("| day | what |", &[], None),
            ("|---|---|", &[], None),
            ("| Monday | gym |", &[3], None),
            ("```\n[[not a link]]\n```", &[2], None),
        ]);
        let (pieces, targets) = pieces(&page, &[1, 2, 3]);
        assert_eq!(
            texts(&pieces),
            [
                "## School\n",
                "Starts at 8 with [the club](wiki:2) and [Maths](wiki:3)<sup>\u{a0}[1](wiki:0)\u{a0}[2](wiki:1)</sup>\n",
                "- one\n  - under it<sup>\u{a0}[1](wiki:4)</sup>\n",
                "- two\n\n  More about it\n",
                "| day | what |\n|---|---|\n| Monday | gym<sup>\u{a0}[3](wiki:5)</sup> |\n",
                "```\n[[not a link]]\n```\n\n<sup>\u{a0}[2](wiki:6)</sup>\n",
            ]
        );
        assert_eq!(target("wiki:2", &targets), Some(&Target::Page(Audience::Private, Uuid::max())));
        assert_eq!(target("wiki:3", &targets), Some(&Target::NewPage("Maths".into())));
        assert_eq!(target("https://example.com", &targets), None);
        let Piece::Block(table) = &pieces[4] else { panic!() };
        assert!(table.gap && table.lines == [7, 8, 9]);
    }

    #[test]
    fn a_link_leads_to_a_file_of_the_page() {
        let file = |path: &str| WikiFile { path: path.into(), size: 1 };
        let page = WikiPage { files: vec![file("references/all dishes.md"), file("plan.py")], ..page(&[]) };
        assert_eq!(linked_file(&page, "./references/all%20dishes.md#fish"), Some("references/all dishes.md"));
        assert_eq!((linked_file(&page, "plan.py"), linked_file(&page, "other.py")), (Some("plan.py"), None));
    }

    #[test]
    fn names_of_other_pages_are_links_too() {
        let mut page = page(&[("Emma takes the bus to [[Football]] with Leo", &[], None)]);
        let mention = |at| WikiMention { at, of: Audience::Home, page: Uuid::nil() };
        page.lines[0].mentions = vec![mention(0..4), mention(40..43)];
        let (pieces, targets) = pieces(&page, &[]);
        assert_eq!(texts(&pieces), ["[Emma](wiki:0) takes the bus to [Football](wiki:1) with [Leo](wiki:2)\n"]);
        let (home, club) = (Target::Page(Audience::Home, Uuid::nil()), Target::Page(Audience::Private, Uuid::max()));
        assert_eq!(targets, [home.clone(), club, home]);
    }

    #[test]
    fn what_comes_from_the_databases_is_told_apart() {
        let table = "```live\nselect day from services\n```";
        let mut page = page(&[
            ("Paid `= sum(paid) from services` on `= max(day) from services`, not `= nothing`", &[], None),
            (table, &[1], None),
        ]);
        let value = |asks: &str, is| WikiValue { asks: asks.into(), is };
        page.values = vec![
            value("sum(paid) from services", WikiValueNow::Text("12*50 [kr]".into())),
            value("nothing", WikiValueNow::Problem("There is no column “nothing”".into())),
        ];
        let (pieces, targets) = pieces(&page, &[1]);
        assert_eq!(texts(&pieces), ["Paid [12\\*50 \\[kr\\]](wiki:0) on […](wiki:1), not [\\(error\\)](wiki:2)\n", ""]);
        let Target::Value { asks, problem: Some(problem) } = &targets[2] else { panic!("{targets:?}") };
        assert_eq!((asks.as_str(), problem.as_str()), ("nothing", "There is no column “nothing”"));
        assert!(matches!(&pieces[1], Piece::Block(block) if block.data.as_deref() == Some(table)));
        assert!(matches!(&pieces[0], Piece::Block(block) if block.data.is_none()));
    }

    #[test]
    fn sources_that_read_the_same_have_one_number() {
        let page = page(&[("One", &[1, 3], None), ("", &[], None), ("Two", &[3, 2], None)]);
        let (pieces, targets) = pieces(&page, &[1, 2, 1]);
        assert_eq!(
            texts(&pieces),
            ["One<sup>\u{a0}[1](wiki:0)</sup>\n", "Two<sup>\u{a0}[1](wiki:1)\u{a0}[2](wiki:2)</sup>\n"]
        );
        let source = |number| Target::Source { number, quote: String::new(), changed: false };
        assert_eq!(targets, [source(1), source(3), source(2)]);
    }

    #[test]
    fn a_page_by_one_person_has_no_numbers() {
        let mut page = page(&[("One", &[1], None), ("", &[], None), ("Two", &[2], None)]);
        let hand = |by: &str| crate::wiki::writing::tests::by_hand(1, by);
        page.sources = vec![hand("Emma"), hand("Emma")];
        assert_eq!(texts(&pieces(&page, &[1, 2]).0), ["One\n", "Two\n"]);
        page.sources[1] = hand("Leo");
        assert!(texts(&pieces(&page, &[1, 2]).0).iter().all(|text| text.contains("<sup>")));
    }

    #[test]
    fn the_rule_of_a_table_has_no_numbers() {
        let page =
            page(&[("| Day | What |", &[1], None), ("|---|:--|", &[1], None), ("| Monday | Football |", &[1], None)]);
        let text = texts(&pieces(&page, &[1]).0).concat();
        assert!(text.contains("\n|---|:--|\n"), "{text}");
        assert!(text.contains("wiki:0"));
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
            texts(&pieces(&page, &[]).0),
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
            "One [^1]\n\nMore\n\nTwo [^2][^1]\nThree\n"
        );
        assert_eq!(
            changed(Change::Add { after: Some(3), text: "- More".into() }),
            "One [^1]\n\nTwo [^2][^1]\nThree\n- More\n"
        );
        assert!(changed(Change::Add { after: None, text: "First".into() }).starts_with("First\nOne [^1]\n"));
    }

    #[test]
    fn a_line_goes_on_with_the_list() {
        assert_eq!(mark("Ås is nice - or not"), ("", "Ås is nice - or not"));
        assert_eq!(mark("  - [X]  Bring Å"), ("  - [X]  ", "Bring Å"));
        assert_eq!(mark("- [link](x)"), ("- ", "[link](x)"));
        assert_eq!(mark("12. Twelve"), ("12. ", "Twelve"));
        assert_eq!(mark("## Over it"), ("## ", "Over it"));
        assert_eq!(mark("> Said"), ("> ", "Said"));
        assert_eq!(mark("-"), ("", "-"));
        let page =
            page(&[("# Packing", &[], None), ("* [x] Skis", &[], None), ("## Food", &[], None), ("Enough", &[], None)]);
        let next = |after| next_mark(&page, after);
        assert_eq!(
            [next(Some(1)), next(Some(2)), next(Some(3)), next(Some(4)), next(None)],
            ["* [ ] ", "* [ ] ", "- ", "", ""]
        );
    }

    #[test]
    fn links_become_words() {
        assert_eq!(plain_links("The [[garden]] and [[Anna|her]] plants [["), "The **garden** and **her** plants [[");
    }
}
