//! Changing a page: a single line of it, or its whole text.

use hub_protocol::{
    wiki::{SaveWikiPage, WikiLine, WikiPage, WikiSource, with_notes},
    wiki_data::{LiveBlock, Shows, fence},
};
use uuid::Uuid;

use super::{Change, heading, mark, next_mark, picture, put, rewritten, speaks_for_itself};

/// Which line somebody writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Line(u32),
    /// A new one, behind this one or at the beginning.
    After(Option<u32>),
}

/// A line while somebody writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writing {
    pub place: Place,
    /// What the line begins with, such as the sign of a list. Nobody has to know about it to write something.
    mark: String,
    /// What there was to begin with.
    pub words: String,
    /// What it rests on. Whoever writes can add and remove some.
    pub sources: Vec<WikiSource>,
    /// Set for a block of data, of which only the query or the program is written then.
    pub shows: Option<Shows>,
    /// It has several lines of its own.
    pub is_code: bool,
}

impl Writing {
    pub fn begin(page: &WikiPage, place: Place) -> Self {
        let line = match place {
            Place::Line(number) => line(page, number),
            Place::After(_) => None,
        };
        let Some(line) = line else {
            let mark = if let Place::After(after) = place { next_mark(page, after) } else { String::new() };
            return Self { place, mark, words: String::new(), sources: Vec::new(), shows: None, is_code: false };
        };
        let sources = line.sources.iter().filter_map(|cite| source(page, cite.source).cloned()).collect();
        let is_code = fence(&line.text).is_some();
        let data = LiveBlock::read(&line.text);
        let (mark, words) = match &data {
            Some(block) => ("", block.code),
            None if is_code => ("", line.text.as_str()),
            None => mark(&line.text),
        };
        let (mark, words, shows) = (mark.to_owned(), words.to_owned(), data.map(|block| block.shows));
        Self { place, mark, words, sources, shows, is_code }
    }

    /// Whether these words are code, which is shown as such.
    pub fn is_code_now(&self, words: &str) -> bool {
        self.shows.is_some() || fence(words.trim()).is_some()
    }

    /// How the rows of a query look, which somebody can change. A program says that itself.
    pub fn shows_rows_as(&self, words: &str) -> Option<Shows> {
        self.shows.filter(|shows| LiveBlock { shows: *shows, code: words }.is_query())
    }

    /// The change that puts `words` there. `None` if there is nothing to change. The page may have come again since
    /// somebody began, with its sources in another order.
    pub fn done(&self, page: &WikiPage, words: &str) -> Option<SaveWikiPage> {
        let mut save = page.unchanged();
        let notes: Vec<u32> = self.sources.iter().map(|source| note(&mut save.sources, source.id)).collect();
        let words = words.trim();
        let code = match self.shows {
            Some(shows) => Some(LiveBlock { shows, code: words }.written()),
            None => fence(words).is_some().then(|| words.to_owned()),
        };
        let with = (!words.is_empty()).then(|| match code {
            Some(code) => with_notes(&code, notes),
            None => {
                let mut lines = in_lines(words);
                if let Some(first) = lines.first_mut().filter(|first| picture(first).is_none()) {
                    // Somebody who writes a sign knows what it does.
                    let mark = if mark(first).0.is_empty() { self.mark.as_str() } else { "" };
                    *first = with_notes(&format!("{mark}{first}"), notes);
                }
                // Without a gap, a picture would go on with the list above.
                lines.join("\n\n")
            }
        });
        let change = match (self.place, with) {
            (Place::Line(line), with) => Change::Replace { line, with },
            (Place::After(after), Some(text)) => Change::Add { after, text },
            (Place::After(_), None) => return None,
        };
        save.text = rewritten(page, &change);
        Some(save)
    }
}

/// The change that ticks or unticks something in a list.
pub fn ticked(page: &WikiPage, number: u32, is_done: bool) -> Option<SaveWikiPage> {
    let line = line(page, number)?;
    let (from, to) = if is_done { ("[ ]", "[x]") } else { ("[x]", "[ ]") };
    let text = line.text.replacen(&from.to_uppercase(), from, 1).replacen(from, to, 1);
    Some(replaced(page, number, Some(with_its_notes(&text, line))))
}

/// The change that says something else in a line and keeps its sign and its sources, or takes it away.
pub fn said_anew(page: &WikiPage, number: u32, words: Option<&str>) -> Option<SaveWikiPage> {
    let line = line(page, number)?;
    let words = words.map(in_one_line).filter(|words| !words.is_empty());
    let with = words.map(|words| with_its_notes(&format!("{}{words}", mark(&line.text).0), line));
    Some(replaced(page, number, with))
}

/// Whether nothing would be left on the page without this line, except for headings.
pub fn is_last(page: &WikiPage, number: u32) -> bool {
    page.lines.iter().all(|line| line.number == number || heading(&line.text).is_some())
}

fn replaced(page: &WikiPage, line: u32, with: Option<String>) -> SaveWikiPage {
    SaveWikiPage { text: rewritten(page, &Change::Replace { line, with }), ..page.unchanged() }
}

fn with_its_notes(text: &str, line: &WikiLine) -> String {
    with_notes(text, line.sources.iter().map(|cite| cite.source))
}

/// What is one line on the page stays one, but a picture has a line to itself.
fn in_lines(words: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in words.lines().map(in_one_line).filter(|line| !line.is_empty()) {
        match lines.last_mut() {
            Some(before) if picture(before).is_none() && picture(&line).is_none() => *before += &format!(" {line}"),
            _ => lines.push(line),
        }
    }
    lines
}

/// What is one line on the page stays one.
fn in_one_line(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn line(page: &WikiPage, number: u32) -> Option<&WikiLine> {
    page.lines.iter().find(|line| line.number == number)
}

/// The source that has this number in the text of the page.
pub fn source(page: &WikiPage, number: u32) -> Option<&WikiSource> {
    page.sources.get((number as usize).checked_sub(1)?)
}

/// The number of the footnote for this source. If the page does not have it yet, it does from now on.
fn note(sources: &mut Vec<Uuid>, source: Uuid) -> u32 {
    let known = sources.iter().position(|known| *known == source);
    let at = known.unwrap_or_else(|| {
        sources.push(source);
        sources.len() - 1
    });
    at as u32 + 1
}

/// Where the number of a source goes when somebody writes at `cursor`, and what to put there.
pub fn cited(text: &str, cursor: usize, number: usize) -> (usize, String) {
    let place = behind_line(text, cursor);
    let before = &text[..place];
    let space = if before.is_empty() || before.ends_with(']') { "" } else { " " };
    (place, format!("{space}[^{number}]"))
}

/// The end of the words in the line where somebody writes.
fn behind_line(text: &str, cursor: usize) -> usize {
    // Nobody has been in the text yet.
    let cursor = if cursor == 0 { text.len() } else { cursor };
    let mut before = &text[..text[cursor..].find('\n').map_or(text.len(), |end| cursor + end)];
    loop {
        before = before.trim_end();
        let begins = before.rfind('\n').map_or(0, |end| end + 1);
        let line = before[begins..].trim_start();
        let Some(row) = line.strip_prefix('|').and_then(|row| row.strip_suffix('|')) else { return before.len() };
        if row.contains(|letter| !matches!(letter, '|' | '-' | ':' | ' ')) {
            // The last bar of a table stays the last.
            return before[..before.len() - 1].trim_end().len();
        }
        // This only separates the header from the rows.
        before = &before[..begins];
    }
}

/// The whole page to change, and the sources whose numbers stand in its text.
pub fn whole(page: &WikiPage) -> (SaveWikiPage, Vec<WikiSource>) {
    let save = page.unchanged();
    if !speaks_for_itself(page) {
        // What the sources are stands beside the text, and the hub writes it anew every time.
        return (SaveWikiPage { text: without_definitions(&save.text), ..save }, page.sources.clone());
    }
    // The hub notes by itself who wrote what is different afterwards.
    let mut text = String::new();
    for line in &page.lines {
        put(&mut text, &line.text, line.gap);
    }
    (SaveWikiPage { text: text.trim_end().to_owned(), sources: Vec::new(), ..save }, Vec::new())
}

/// The text without the lines at its end that say what the sources are.
fn without_definitions(text: &str) -> String {
    let is_definition = |line: &&str| line.strip_prefix("[^").is_some_and(|rest| rest.contains("]:"));
    let lines: Vec<&str> = text.lines().filter(|line| !is_definition(line)).collect();
    lines.join("\n").trim_end().to_owned()
}

#[cfg(test)]
pub mod tests {
    use hub_protocol::wiki::{AppliesTo, WikiSource};

    use super::*;
    use crate::wiki::tests::page;

    pub fn by_hand(id: u128, by: &str) -> WikiSource {
        WikiSource { by: Some(by.into()), ..source(id) }
    }

    fn source(id: u128) -> WikiSource {
        WikiSource {
            id: Uuid::from_u128(id),
            kind: "hand".into(),
            title: String::new(),
            part: None,
            thing: None,
            talk: None,
            message: None,
            said_in: Default::default(),
            address: None,
            by: None,
            at: None,
            text: String::new(),
            outside: false,
            version: None,
        }
    }

    #[test]
    fn a_line_keeps_its_sign_and_its_sources() {
        let mut page = page(&[("## To do", &[], None), ("- [ ] Tent", &[2], None), ("- [X] Map", &[1], None)]);
        page.sources = vec![source(1), source(2)];
        let mut tent = Writing::begin(&page, Place::Line(2));
        assert_eq!((tent.words.as_str(), tent.sources.as_slice()), ("Tent", &page.sources[1..]));
        tent.sources.push(source(3));
        let saved = tent.done(&page, " A red\ntent ").unwrap();
        assert_eq!(saved.text, "## To do\n- [ ] A red tent [^2][^3]\n- [X] Map [^1]\n");
        assert_eq!(saved.sources, [1, 2, 3].map(Uuid::from_u128));
        assert_eq!(tent.done(&page, "").unwrap().text, "## To do\n- [X] Map [^1]\n");
        // A new one goes on with the list, unless somebody writes another sign.
        let new = Writing::begin(&page, Place::After(Some(3)));
        assert!(new.done(&page, "Rope").unwrap().text.ends_with("- [X] Map [^1]\n- [ ] Rope\n"));
        assert!(new.done(&page, "- Rope").unwrap().text.ends_with("- [X] Map [^1]\n- Rope\n"));
        assert_eq!(new.done(&page, " "), None);

        assert_eq!(ticked(&page, 3, false).unwrap().text, "## To do\n- [ ] Tent [^2]\n- [ ] Map [^1]\n");
        assert_eq!(ticked(&page, 2, true).unwrap().text, "## To do\n- [x] Tent [^2]\n- [X] Map [^1]\n");
        assert_eq!(said_anew(&page, 2, Some("Rope")).unwrap().text, "## To do\n- [ ] Rope [^2]\n- [X] Map [^1]\n");
        assert_eq!(said_anew(&page, 9, None), None);
        assert!(!is_last(&page, 2));
    }

    #[test]
    fn a_picture_has_a_line_to_itself() {
        let there = page(&[("Our boiler", &[], None), ("- The pump", &[], None)]);
        let after = |words: &str| {
            let writing = Writing::begin(&there, Place::After(Some(2)));
            writing.done(&there, words).unwrap().text
        };
        assert_eq!(
            after("It is\nold\n![Boiler](boiler-1.jpg)\n"),
            "Our boiler\n- The pump\n- It is old\n\n![Boiler](boiler-1.jpg)\n"
        );
        assert_eq!(after("![Boiler](boiler-1.jpg)"), "Our boiler\n- The pump\n\n![Boiler](boiler-1.jpg)\n");
        assert_eq!(picture("![](boiler-1.jpg) "), Some(("", "boiler-1.jpg")));
        for other in ["See ![Boiler](boiler-1.jpg)", "[Boiler](boiler-1.jpg)", "![A](a.jpg) ![B](b.jpg)"] {
            assert_eq!(picture(other), None, "{other}");
        }
    }

    #[test]
    fn code_is_written_without_what_is_around_it() {
        let live = LiveBlock { shows: Shows::Table, code: "select day from services" }.written();
        let page = page(&[(live.as_str(), &[], None)]);
        let block = Writing::begin(&page, Place::Line(1));
        assert_eq!(
            (block.words.as_str(), block.shows, block.is_code),
            ("select day from services", Some(Shows::Table), true)
        );
        let saved = block.done(&page, "select day\nfrom visits").unwrap();
        assert_eq!(LiveBlock::read(saved.text.trim_end()).unwrap().code, "select day\nfrom visits");
        assert!(is_last(&page, 1));
    }

    #[test]
    fn a_source_is_named_behind_the_words() {
        assert_eq!(cited("Red\nBlue", 2, 3), (3, " [^3]".into()));
        assert_eq!(cited("Red [^1]", 0, 2), (8, "[^2]".into()));
    }

    #[test]
    fn nobody_sees_numbers_that_only_say_who_wrote_it() {
        let mut page = page(&[("Size 38", &[1], None), ("", &[], None), ("- Red", &[2], None)]);
        page.text = "Size 38 [^1]\n\n- Red [^2]\n\n[^1]: Emma\n[^2]: Leo\n".into();
        page.sources = vec![by_hand(1, "Emma"), by_hand(2, "Leo")];
        let (save, sources) = whole(&page);
        assert_eq!((save.text.as_str(), sources.len(), save.sources.len()), ("Size 38 [^1]\n\n- Red [^2]", 2, 2));

        page.card.applies_to = Some(AppliesTo::WhenItFits);
        let (save, sources) = whole(&page);
        assert_eq!((save.text.as_str(), sources, save.sources), ("Size 38\n\n- Red", vec![], vec![]));
        page.sources[1].kind = "mail".into();
        assert_eq!(whole(&page).0.text, "Size 38 [^1]\n\n- Red [^2]");
        (page.card.applies_to, page.sources[1]) = (None, by_hand(2, "Emma"));
        assert_eq!(whole(&page).0.text, "Size 38\n\n- Red");
    }

    #[test]
    fn what_the_sources_are_is_not_part_of_the_text() {
        let text = "Size 38 [^1]\n\n## Shoes\nRed\n\n[^1]: “38 now”, Anna\n[^2]: Bill\n";
        assert_eq!(without_definitions(text), "Size 38 [^1]\n\n## Shoes\nRed");
    }
    #[test]
    fn the_number_of_a_source_stands_behind_the_words() {
        let text = "Leaks since May\n\n| Code | Means |\n|---|---|\n| E04 | Too little water |\n";
        let behind = |words: &str| {
            let place = behind_line(text, text.find(words).unwrap() + 1);
            text[..place].lines().last().unwrap().to_owned()
        };
        assert_eq!(behind("since"), "Leaks since May");
        assert_eq!(behind("Code"), "| Code | Means");
        assert_eq!(behind("---|---"), "| Code | Means");
        assert_eq!(behind("little"), "| E04 | Too little water");
        assert_eq!(behind_line(text, 16), 15, "a new line that is still empty");
        assert_eq!(behind_line(text, 0), text.len() - 3, "nobody has been in the text");
        assert_eq!(behind_line("", 0), 0);
    }
}
