//! Long documents in parts: what is where, some of it, and where something is written.
//!
//! Lines are counted from 1 on every page, and a document without pages is one page. A line that is as long as a chapter
//! counts as several, so that everything can be read bit by bit.

use std::collections::{HashMap, HashSet};

use hub_search::Folded;

use crate::TextPage;

/// How many characters the place of a section takes in an outline, next to its title.
const A_PLACE: usize = 40;
/// What stands at the top of so many pages in a row, but not of most pages, is what a part of the document is called.
const PAGES_OF_A_PART: usize = 3;
/// How far down the first line of a page can be, below its number and the name of the document.
const TOP: usize = 12;
/// Characters of a heading.
const LONGEST: usize = 120;
/// How many lines around a place are shown with it.
const AROUND: usize = 2;
/// Places that say the same, except for numbers, are shown so often before others with fewer of the words.
const OF_ONE_KIND: usize = 3;
/// Characters without a heading that need no further places in an outline.
const STRETCH: usize = 10_000;
/// Bytes of a line.
const LONGEST_LINE: usize = 1_000;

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
}

/// What is written on one page, or some of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub page: u32,
    /// Where it begins on the page.
    pub line: usize,
    /// How many there are.
    pub lines: usize,
    pub text: String,
}

/// How many lines a page has.
pub fn length(text: &str) -> usize {
    lines(text).count()
}

/// The lines of a page as they are counted here.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().flat_map(|line| {
        let mut rest = Some(line);
        std::iter::from_fn(move || {
            let line = rest?;
            if line.len() <= LONGEST_LINE {
                return rest.take();
            }
            let most = line.floor_char_boundary(LONGEST_LINE);
            let end = line[..most].rfind(' ').map_or(most, |at| at + 1);
            rest = Some(&line[end..]);
            Some(&line[..end])
        })
    })
}

/// What is where, in about so many characters. Pages without a name or a heading are left out if there are others. If none
/// has one, such as in papers that somebody has put together, the pages are called by how they begin. So is every stretch
/// of what goes on for long without a heading.
pub fn outline(pages: &[TextPage], room: usize) -> Vec<Section> {
    let mut sections = headings(pages);
    if pages.len() > 1 && sections.iter().all(|section| section.title.is_empty()) {
        let tops = tops(pages);
        if !tops.is_empty() {
            sections = tops;
        }
    }
    let written: usize = pages.iter().map(|page| page.text.chars().count()).sum();
    let most = (room / (LONGEST + A_PLACE)).max(1);
    sections = with_stretches(pages, sections, STRETCH.max(written / most));
    let size = |all: &[Section]| all.iter().map(|one| one.title.chars().count() + A_PLACE).sum::<usize>();
    while size(&sections) > room && sections.len() > 1 {
        let deepest = sections.iter().map(|section| section.level).max().unwrap_or_default();
        let is_above = |section: &Section| section.level < deepest;
        if sections.iter().filter(|section| is_above(section)).count() > 1 {
            sections.retain(is_above);
        } else {
            let mut stays = [true, false].into_iter().cycle();
            sections.retain(|section| is_above(section) || stays.next().unwrap_or(true));
        }
    }
    sections
}

/// How pages begin that have no headings. What stands at the top of all of them says nothing, and what stands at the top of
/// some in a row is the name of that part.
fn tops(pages: &[TextPage]) -> Vec<Section> {
    let firsts = |page: &TextPage| -> Vec<(usize, String, String)> {
        let lines = (1..).zip(lines(&page.text)).map(|(nr, line)| (nr, line.trim(), letters(line)));
        let lines = lines.filter(|(_, _, plain)| plain.chars().count() > 2).take(TOP);
        lines.map(|(nr, line, plain)| (nr, line.chars().take(LONGEST).collect(), plain)).collect()
    };
    let all: Vec<_> = pages.iter().map(|page| (page, firsts(page))).collect();
    let mut on: HashMap<&str, usize> = HashMap::new();
    for (_, lines) in &all {
        for line in lines.iter().map(|(_, _, plain)| plain.as_str()).collect::<HashSet<_>>() {
            *on.entry(line).or_default() += 1;
        }
    }
    let count = |plain: &str| on.get(plain).copied().unwrap_or_default();
    // The same with their numbers, but without that of the page.
    let mut exactly_on: HashMap<String, usize> = HashMap::new();
    for (page, lines) in &all {
        for line in lines.iter().map(|(_, line, _)| without_number(line, page.page)).collect::<HashSet<_>>() {
            *exactly_on.entry(line).or_default() += 1;
        }
    }
    // Shorter ones are mostly the number of the page, such as “Page 3 of 24” without the numbers.
    let is_a_name = |plain: &str| plain.chars().count() > 8;
    let is_of_a_part = |plain: &str| is_a_name(plain) && (PAGES_OF_A_PART..=pages.len() / 2).contains(&count(plain));
    let section = |page: &TextPage, line, level, title: &str| {
        let (lines, characters) = (length(&page.text), page.text.chars().count());
        Section { page: page.page, line, level, title: title.to_owned(), lines, characters }
    };
    let (mut sections, mut part) = (Vec::new(), None);
    for (page, lines) in &all {
        let of_a_part = lines.iter().find(|(_, _, plain)| is_of_a_part(plain));
        if let Some((line, title, plain)) = of_a_part
            && part != Some(plain)
        {
            sections.push(section(page, *line, 1, title));
        }
        part = of_a_part.map(|(_, _, plain)| plain);
        if let Some((line, title, _)) = lines.iter().find(|(_, _, plain)| count(plain) < PAGES_OF_A_PART) {
            sections.push(section(page, *line, if part.is_some() { 2 } else { 1 }, title));
        } else if let Some((line, title, _)) = lines.iter().find(|(_, line, plain)| {
            is_a_name(plain) && exactly_on.get(&without_number(line, page.page)).is_some_and(|on| *on < PAGES_OF_A_PART)
        }) {
            // Names that only differ in their numbers say less, so they are the first to go if there is no room.
            sections.push(section(page, *line, if part.is_some() { 3 } else { 2 }, title));
        }
    }
    sections
}

fn without_number(line: &str, number: u32) -> String {
    let number = number.to_string();
    let words = line.split(|c: char| !c.is_alphanumeric()).filter(|word| *word != number);
    words.collect::<Vec<_>>().join(" ")
}

/// Divides what goes on without a heading for more than so many characters.
fn with_stretches(pages: &[TextPage], sections: Vec<Section>, long: usize) -> Vec<Section> {
    let mut all = Vec::with_capacity(sections.len());
    let mut sections = sections.into_iter().peekable();
    for page in pages {
        let lines: Vec<&str> = lines(&page.text).collect();
        while let Some(section) = sections.next_if(|section| section.page == page.page) {
            let end = section.line - 1 + section.lines;
            let end = sections.peek().filter(|next| next.page == page.page).map_or(end, |next| end.min(next.line - 1));
            let own = lines.get(section.line - 1..end).unwrap_or_default();
            let mut stretches: Vec<Section> = Vec::new();
            for (line, text) in (section.line..).zip(own) {
                let is_full = stretches.last().is_none_or(|stretch| stretch.characters >= long);
                if is_full && !text.trim().is_empty() {
                    let title = text.trim().chars().take(LONGEST).collect();
                    let level = section.level + 1;
                    stretches.push(Section { page: page.page, line, level, title, lines: 0, characters: 0 });
                }
                if let Some(stretch) = stretches.last_mut() {
                    stretch.lines += 1;
                    stretch.characters += text.chars().count() + 1;
                }
            }
            // The first one begins where the section does.
            let is_named = !section.title.is_empty();
            let is_long = stretches.len() > 1;
            if is_named || !is_long {
                all.push(section);
            }
            if is_long {
                all.extend(stretches.into_iter().skip(usize::from(is_named)));
            }
        }
    }
    all
}

/// The names of pages and the headings on them.
fn headings(pages: &[TextPage]) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for page in pages {
        let title = page.name.clone().unwrap_or_default();
        sections.push(Section { page: page.page, line: 1, level: 0, title, lines: 0, characters: 0 });
        let mut count = 0;
        for (nr, line) in (1..).zip(lines(&page.text)) {
            count = nr;
            if let Some((level, title)) = heading(line) {
                let title = title.chars().take(LONGEST).collect();
                sections.push(Section { page: page.page, line: nr, level, title, lines: 0, characters: 0 });
            }
        }
        // Everything on this page that is still open ends here.
        let lengths: Vec<usize> = lines(&page.text).map(|line| line.chars().count() + 1).collect();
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
    sections
}

/// What is written from this line of this page on, until the end of another page, as far as it fits into so many characters.
/// Also says on which page and line the rest begins. Pages with nothing on them are left out.
pub fn excerpt(
    pages: &[TextPage],
    (first, line): (u32, usize),
    last: u32,
    mut room: usize,
) -> (Vec<Piece>, Option<(u32, usize)>) {
    let mut pieces = Vec::new();
    for page in pages.iter().filter(|page| (first..=last).contains(&page.page)) {
        let begin = if page.page == first { line.max(1) } else { 1 };
        let mut piece = Piece { page: page.page, line: begin, lines: 0, text: String::new() };
        let mut rest = None;
        for (nr, line) in (1..).zip(lines(&page.text)).skip(begin - 1) {
            let length = line.chars().count() + 1;
            if length > room {
                rest = Some((page.page, nr));
                break;
            }
            room -= length;
            piece.lines += 1;
            piece.text += line;
            piece.text.push('\n');
        }
        if !piece.text.trim().is_empty() {
            pieces.push(piece);
        }
        if rest.is_some() {
            return (pieces, rest);
        }
    }
    let next = pages.iter().find(|page| page.page > last && !page.text.trim().is_empty());
    (pieces, next.map(|page| (page.page, 1)))
}

/// Where words are written, also within longer words, and how many places there are in all. Those with the most of them come
/// first, and a word counts for more the less often it is written there.
pub fn find(pages: &[TextPage], words: &str, most: usize) -> (Vec<Line>, usize) {
    let folded = Folded::new(words).text;
    let words: HashSet<&str> = folded.split(' ').filter(|word| word.chars().count() > 1).collect();
    let words: Vec<&str> = words.into_iter().collect();
    let all: Vec<(&TextPage, Vec<&str>)> = pages.iter().map(|page| (page, lines(&page.text).collect())).collect();
    // Which of the words each line has.
    let has: Vec<Vec<Vec<usize>>> = all
        .iter()
        .map(|(_, lines)| {
            let has = |line: &&str| {
                let line = Folded::new(line).text;
                (0..words.len()).filter(|word| line.contains(words[*word])).collect()
            };
            lines.iter().map(has).collect()
        })
        .collect();
    let mut on = vec![0_usize; words.len()];
    for word in has.iter().flatten().flatten() {
        on[*word] += 1;
    }
    let count: usize = has.iter().map(Vec::len).sum();
    let weight = |word: &usize| (1.0 + count as f64 / on[*word].max(1) as f64).ln();

    let mut found: Vec<(usize, f64, Line)> = Vec::new();
    let mut of_one_kind: HashMap<String, usize> = HashMap::new();
    for ((page, lines), has) in all.iter().zip(&has) {
        let mut nr = 0;
        while nr < lines.len() {
            if has[nr].is_empty() {
                nr += 1;
                continue;
            }
            // What is close together is one place.
            let begin = nr.saturating_sub(AROUND);
            let mut end = nr;
            while let Some(next) = (end + 1..=end + 2 * AROUND).find(|at| has.get(*at).is_some_and(|it| !it.is_empty()))
                && next - nr < 12
            {
                end = next;
            }
            let there: HashSet<&usize> = has[nr..=end].iter().flatten().collect();
            let weight = there.into_iter().map(weight).sum();
            let kind = (nr..=end).filter(|at| !has[*at].is_empty()).map(|at| letters(lines[at])).collect();
            let before = of_one_kind.entry(kind).or_default();
            let text = lines[begin..(end + 1 + AROUND).min(lines.len())].join("\n");
            found.push((*before / OF_ONE_KIND, weight, Line { page: page.page, line: begin + 1, text }));
            *before += 1;
            nr = end + 1;
        }
    }
    found.sort_by(|(turn, weight, _), (other, lighter, _)| turn.cmp(other).then(lighter.total_cmp(weight)));
    let count = found.len();
    (found.into_iter().take(most).map(|(_, _, line)| line).collect(), count)
}

/// Only the letters of a line, to see whether two say the same except for numbers.
fn letters(line: &str) -> String {
    line.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect()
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
        outline(text, usize::MAX).into_iter().map(|it| (it.page, it.line, it.level, it.title, it.lines)).collect()
    }

    #[test]
    fn headings_and_how_long_they_are() {
        let all = text(&[(None, "# House\nold\n## Roof\nnew\nred\n## Walls\n# Garden\ngreen")]);
        let of = |line, level, title: &str, lines| (1, line, level, title.to_owned(), lines);
        assert_eq!(
            shown(&all),
            [of(1, 1, "House", 6), of(3, 2, "Roof", 3), of(6, 2, "Walls", 1), of(7, 1, "Garden", 2)]
        );
        assert_eq!(outline(&all, 1_000)[3].characters, 15);
    }

    #[test]
    fn pages_with_names_and_without() {
        let sheets = text(&[(Some("Costs"), "a\tb\nc\td"), (Some("Photos"), "")]);
        assert_eq!(shown(&sheets), [(1, 1, 0, "Costs".into(), 2), (2, 1, 0, "Photos".into(), 0)]);
        // Nothing is known about them other than how long they are.
        let plain = text(&[(None, "1"), (None, "2\n3")]);
        assert_eq!(shown(&plain), [(1, 1, 0, String::new(), 1), (2, 1, 0, String::new(), 2)]);
        let book = text(&[(Some("The sea"), "# The sea\nblue"), (None, "")]);
        assert_eq!(shown(&book), [(1, 1, 1, "The sea".into(), 2)]);
    }

    #[test]
    fn long_texts_without_headings() {
        let day = |nr: usize| format!("Day {nr}\n{}\n", "It rained. ".repeat(80).trim_end());
        let diary: String = (1..=100).map(day).collect();
        let place = |it: &Section| (it.line, it.level, it.title.clone(), it.lines);
        let of = |line, level, title: &str, lines| (line, level, title.to_owned(), lines);
        let sections = outline(&text(&[(None, &diary)]), 100_000);
        assert_eq!(place(&sections[0]), of(1, 1, "Day 1", 24));
        assert_eq!(place(&sections[1]), of(25, 1, "Day 13", 24));
        assert_eq!(sections.iter().map(|section| section.lines).sum::<usize>(), 200);
        // One heading doesn't say more about all that follows.
        let named = outline(&text(&[(None, &format!("# Diary\n{diary}"))]), 100_000);
        assert_eq!(place(&named[0]), of(1, 1, "Diary", 201));
        assert_eq!(place(&named[1]), of(26, 2, "Day 13", 24));
        // The less room there is, the longer they are, but they still lead to everything.
        let short = outline(&text(&[(None, &diary)]), 500);
        assert_eq!(short.len(), 3);
        assert_eq!(short.iter().map(|section| section.lines).sum::<usize>(), 200);
    }

    #[test]
    fn papers_that_somebody_has_put_together() {
        let mut papers = vec!["Bjørkåsen 12\nFor sale: a house with a garden".to_owned()];
        let about = ["Summary", "The roof", "The bathroom", "The drains"];
        papers
            .extend((1..).zip(about).map(|(nr, about)| format!("Bjørkåsen 12\nSurvey, page {nr} of 4\n{about}\nold")));
        papers.extend(["Bjørkåsen 12\n7", "Bjørkåsen 12\nBylaws\nold", "Bjørkåsen 12\nMap"].map(Into::into));
        let all = text(&papers.iter().map(|text| (None, text.as_str())).collect::<Vec<_>>());
        let names: Vec<_> =
            shown(&all).into_iter().map(|(page, line, level, title, _)| (page, line, level, title)).collect();
        let of = |page, line, level, title: &str| (page, line, level, title.to_owned());
        let expected = [
            of(1, 2, 1, "For sale: a house with a garden"),
            of(2, 2, 1, "Survey, page 1 of 4"),
            of(2, 3, 2, "Summary"),
            of(3, 3, 2, "The roof"),
            of(4, 3, 2, "The bathroom"),
            of(5, 3, 2, "The drains"),
            of(7, 2, 1, "Bylaws"),
            of(8, 2, 1, "Map"),
        ];
        assert_eq!(names, expected);
        // With little room, only the parts are left, and then some of them.
        let titles = |room| outline(&all, room).into_iter().map(|one| one.title).collect::<Vec<_>>();
        assert_eq!(titles(250), ["For sale: a house with a garden", "Survey, page 1 of 4", "Bylaws", "Map"]);
        assert_eq!(titles(140), ["For sale: a house with a garden", "Bylaws"]);
    }

    #[test]
    fn everything_can_be_read_bit_by_bit() {
        let chapter = "word ".repeat(1_000);
        let all = text(&[(None, "one\ntwo\nthree"), (None, ""), (None, &chapter), (None, "the end")]);
        let piece = |page, line, lines, text: &str| Piece { page, line, lines, text: text.into() };
        assert_eq!(excerpt(&all, (1, 2), 1, 100), (vec![piece(1, 2, 2, "two\nthree\n")], Some((3, 1))));
        assert_eq!(excerpt(&all, (1, 1), 1, 9), (vec![piece(1, 1, 2, "one\ntwo\n")], Some((1, 3))));
        assert_eq!(excerpt(&all, (4, 1), 9, 100), (vec![piece(4, 1, 1, "the end\n")], None));

        let (mut place, mut read) = (Some((1, 1)), String::new());
        while let Some(from) = place {
            let (pieces, next) = excerpt(&all, from, 4, 1_200);
            assert!(next.is_none_or(|next| next > from));
            read.extend(pieces.into_iter().map(|piece| piece.text));
            place = next;
        }
        assert_eq!(read.matches("word").count(), 1_000);
        assert!(read.starts_with("one\n") && read.ends_with("the end\n"));
    }

    #[test]
    fn finds_places() {
        let all = text(&[
            (None, "one\ntwo\nDishwasher\nfour\nfive\nsix\nseven\neight\nnine"),
            (None, "The warranty of the dishwasher\nis five years"),
        ]);
        let (found, count) = find(&all, "warranty dishwasher", 5);
        assert_eq!((found[0].page, found[0].line), (2, 1));
        assert_eq!((found[1].page, found[1].line, found[1].text.as_str()), (1, 1, "one\ntwo\nDishwasher\nfour\nfive"));
        assert_eq!((found.len(), count, find(&all, "garden", 5).1), (2, 2, 0));
    }

    #[test]
    fn what_is_rare_comes_before_what_is_everywhere() {
        let mut pages = vec!["Fee and road\nThe road is cleared of snow".to_owned(); 20];
        pages
            .extend((1..=20).map(|house| format!("Case {house}\nThe room in number {house} may be used as a bedroom")));
        pages.push("The room next to the road is only for storage".into());
        let pages: Vec<_> = pages.iter().map(|page| (None, page.as_str())).collect();
        let all = text(&pages);
        let on = |words| find(&all, words, 5).0.into_iter().map(|place| place.page).collect::<Vec<_>>();
        assert_eq!(on("road storage")[..2], [41, 1]);
        // Some of those that say the same, and then the others.
        assert_eq!(on("room bedroom"), [21, 22, 23, 41, 24]);
        assert_eq!(find(&all, "room bedroom", 5).1, 21);
    }

    #[test]
    fn letters_that_differ_in_their_numbers() {
        let letter = |nr: usize| format!("Letters\nPage {nr} of 9\nDecision in case {}/12\nIt is approved.", 1990 + nr);
        let letters: Vec<String> = (1..=9).map(letter).collect();
        let all = text(&letters.iter().map(|letter| (None, letter.as_str())).collect::<Vec<_>>());
        let shown = shown(&all);
        assert_eq!(shown.len(), 9);
        assert_eq!(shown[2], (3, 3, 2, "Decision in case 1993/12".into(), 4));
    }
}
