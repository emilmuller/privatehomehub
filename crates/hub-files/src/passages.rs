//! Long documents in parts: what is where, some of it, and where something is written.
//!
//! Lines are counted from 1 on every page, and a document without pages is one page.

use std::ops::RangeInclusive;

use hub_search::Folded;

use crate::TextPage;

/// Headings in an outline. Below that are only the ones of higher levels.
const MOST_HEADINGS: usize = 200;
/// Characters of a heading.
const LONGEST: usize = 120;
/// How many lines around a place are shown with it.
const AROUND: usize = 2;

/// A page, a sheet, a chapter, or something with a heading in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub page: u32,
    /// Where it begins on the page.
    pub line: usize,
    /// 0 for a whole page, or that of a heading from 1.
    pub level: usize,
    /// Empty for a page without a name.
    pub title: String,
    /// Up to the next one of the same level, or of a higher one.
    pub lines: usize,
    pub characters: usize,
}

/// A place where words are written, with the lines around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub page: u32,
    /// Of the first line that is shown.
    pub line: usize,
    pub text: String,
    /// How many of the words are there.
    pub words: usize,
}

/// What is where. Pages without a name or a heading are left out if there are others.
pub fn outline(pages: &[TextPage]) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for page in pages {
        let title = page.name.clone().unwrap_or_default();
        sections.push(Section { page: page.page, line: 1, level: 0, title, lines: 0, characters: 0 });
        let mut count = 0;
        for (nr, line) in (1..).zip(page.text.lines()) {
            count = nr;
            if let Some((level, title)) = heading(line) {
                let title = title.chars().take(LONGEST).collect();
                sections.push(Section { page: page.page, line: nr, level, title, lines: 0, characters: 0 });
            }
        }
        // Everything on this page that is still open ends here.
        let lengths: Vec<usize> = page.text.lines().map(|line| line.chars().count() + 1).collect();
        let from = sections.iter().rposition(|section| section.level == 0).unwrap_or_default();
        for at in from..sections.len() {
            let level = sections[at].level;
            let next = sections[at + 1..].iter().find(|next| next.level <= level);
            let end = next.map_or(count + 1, |next| next.line);
            let begin = sections[at].line;
            sections[at].lines = end.saturating_sub(begin);
            sections[at].characters = lengths.get(begin - 1..end - 1).into_iter().flatten().sum();
        }
    }
    if sections.iter().any(|section| !section.title.is_empty()) {
        // A page is named by the heading at its top.
        let same: Vec<bool> = (0..sections.len())
            .map(|at| {
                let next = sections.get(at + 1).filter(|next| next.level > 0);
                let (section, is_named) = (&sections[at], !sections[at].title.is_empty());
                section.level == 0 && next.is_some_and(|next| !is_named || next.title == section.title)
                    || section.level == 0 && !is_named && section.lines == 0
            })
            .collect();
        let mut same = same.into_iter();
        sections.retain(|_| !same.next().unwrap_or_default());
    }
    let mut deepest = 6;
    while sections.len() > MOST_HEADINGS && deepest > 0 {
        sections.retain(|section| section.level < deepest);
        deepest -= 1;
    }
    sections
}

/// Some lines of a page.
pub fn lines(pages: &[TextPage], page: u32, lines: RangeInclusive<usize>) -> Option<String> {
    let all = pages.iter().find(|it| it.page == page)?.text.lines();
    let count = (lines.end() + 1).saturating_sub(*lines.start());
    Some(all.skip(lines.start().saturating_sub(1)).take(count).collect::<Vec<_>>().join("\n"))
}

/// Where words are written, also within longer words. Lines with the most of them come first.
pub fn find(pages: &[TextPage], words: &str, most: usize) -> Vec<Line> {
    let folded = Folded::new(words).text;
    let words: Vec<&str> = folded.split(' ').filter(|word| word.chars().count() > 1).collect();
    let mut found: Vec<Line> = Vec::new();
    for page in pages {
        let lines: Vec<&str> = page.text.lines().collect();
        let counts: Vec<usize> = lines
            .iter()
            .map(|line| {
                let line = Folded::new(line).text;
                words.iter().filter(|word| line.contains(**word)).count()
            })
            .collect();
        let mut nr = 0;
        while nr < lines.len() {
            if counts[nr] == 0 {
                nr += 1;
                continue;
            }
            // What is close together is one place.
            let begin = nr.saturating_sub(AROUND);
            let mut end = nr;
            while let Some(next) = (end + 1..=end + 2 * AROUND).find(|at| counts.get(*at).is_some_and(|it| *it > 0))
                && next - nr < 12
            {
                end = next;
            }
            let words = counts[nr..=end].iter().copied().max().unwrap_or_default();
            let shown = lines[begin..(end + 1 + AROUND).min(lines.len())].join("\n");
            found.push(Line { page: page.page, line: begin + 1, text: shown, words });
            nr = end + 1;
        }
    }
    found.sort_by_key(|line| std::cmp::Reverse(line.words));
    found.truncate(most);
    found
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    let title = line.get(level..)?.strip_prefix(' ')?.trim();
    ((1..=6).contains(&level) && !title.is_empty()).then_some((level, title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(pages: &[(Option<&str>, &str)]) -> Vec<TextPage> {
        let page = |(page, (name, text)): (u32, &(Option<&str>, &str))| TextPage {
            page,
            name: name.map(Into::into),
            text: (*text).into(),
            seen: false,
        };
        (1..).zip(pages).map(page).collect()
    }

    fn shown(text: &[TextPage]) -> Vec<(u32, usize, usize, String, usize)> {
        outline(text).into_iter().map(|it| (it.page, it.line, it.level, it.title, it.lines)).collect()
    }

    #[test]
    fn headings_and_how_long_they_are() {
        let all = text(&[(None, "# House\nold\n## Roof\nnew\nred\n## Walls\n# Garden\ngreen")]);
        let of = |line, level, title: &str, lines| (1, line, level, title.to_owned(), lines);
        assert_eq!(
            shown(&all),
            [of(1, 1, "House", 6), of(3, 2, "Roof", 3), of(6, 2, "Walls", 1), of(7, 1, "Garden", 2)]
        );
        assert_eq!(lines(&all, 1, 3..=4).unwrap(), "## Roof\nnew");
        assert_eq!(lines(&all, 2, 3..=4), None);
        assert_eq!(outline(&all)[3].characters, 15);
    }

    #[test]
    fn pages_with_names_and_without() {
        let sheets = text(&[(Some("Costs"), "a\tb\nc\td"), (Some("Photos"), "")]);
        assert_eq!(shown(&sheets), [(1, 1, 0, "Costs".into(), 2), (2, 1, 0, "Photos".into(), 0)]);
        // Nothing is known about them other than how long they are.
        let plain = text(&[(None, "one"), (None, "two\nthree")]);
        assert_eq!(shown(&plain), [(1, 1, 0, String::new(), 1), (2, 1, 0, String::new(), 2)]);
        let book = text(&[(Some("The sea"), "# The sea\nblue"), (None, "")]);
        assert_eq!(shown(&book), [(1, 1, 1, "The sea".into(), 2)]);
    }

    #[test]
    fn finds_places() {
        let all = text(&[
            (None, "one\ntwo\nDishwasher\nfour\nfive\nsix\nseven\neight\nnine"),
            (None, "The warranty of the dishwasher\nis five years"),
        ]);
        let found = find(&all, "warranty dishwasher", 5);
        assert_eq!((found[0].page, found[0].line, found[0].words), (2, 1, 2));
        assert_eq!((found[1].page, found[1].line, found[1].text.as_str()), (1, 1, "one\ntwo\nDishwasher\nfour\nfive"));
        assert_eq!(found.len(), 2);
        assert!(find(&all, "garden", 5).is_empty());
    }
}
