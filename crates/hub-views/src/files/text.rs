//! How a text is written in its file, and what is in it.

use std::{borrow::Cow, ops::Range};

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};

const MARK: &str = "\u{feff}";

/// What stays as it was when somebody changes the text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Form {
    /// It begins with a mark that says how it is written.
    is_marked: bool,
    /// Its lines end the way Windows does it.
    is_windows: bool,
}

/// The text in a file, or nothing if there is something else in it.
pub fn read(bytes: &[u8]) -> Option<(String, Form)> {
    let marked = Encoding::for_bom(bytes);
    let text = match marked {
        Some((encoding, length)) => encoding.decode_without_bom_handling_and_without_replacement(&bytes[length..])?,
        None if bytes.contains(&0) => return None,
        // Whatever is not written like everything today is from an older program on Windows.
        None => UTF_8
            .decode_without_bom_handling_and_without_replacement(bytes)
            .unwrap_or_else(|| WINDOWS_1252.decode_without_bom_handling(bytes).0),
    };
    if text.contains('\0') {
        return None;
    }
    let lines = text.matches('\n').count();
    let is_windows = lines > 0 && text.matches("\r\n").count() == lines;
    let form = Form { is_marked: marked.is_some_and(|(encoding, _)| encoding == UTF_8), is_windows };
    Some((if is_windows { text.replace("\r\n", "\n") } else { text.into_owned() }, form))
}

/// What to put in the file for this text.
pub fn written(text: &str, form: Form) -> Vec<u8> {
    let mark = if form.is_marked { MARK } else { "" };
    let text = if form.is_windows { text.replace('\n', "\r\n") } else { text.to_owned() };
    [mark.as_bytes(), text.as_bytes()].concat()
}

/// The name that colors go by. Nothing for plain words.
pub fn language_of(name: &str) -> Option<&str> {
    let name = name.trim_end_matches(['.', ' ']);
    let ending = name.rsplit('.').next().unwrap_or(name);
    let is_plain = ["txt", "text", "log", "srt", "vtt"].iter().any(|plain| ending.eq_ignore_ascii_case(plain));
    let is_document = !name.contains('.') && !["makefile", "dockerfile", "justfile"].contains(&&*name.to_lowercase());
    (!is_plain && !is_document).then_some(ending)
}

/// Where the box to tick is in a text that was drawn a little differently.
pub fn same_box(text: &str, drawn: &str, at: Range<usize>) -> Option<Range<usize>> {
    let boxes = |text: &str| -> Vec<usize> {
        let mut all: Vec<usize> =
            ["[ ]", "[x]", "[X]"].iter().flat_map(|one| text.match_indices(one)).map(|it| it.0).collect();
        all.sort_unstable();
        all
    };
    let index = boxes(drawn).binary_search(&at.start).ok()?;
    boxes(text).get(index).map(|start| *start..*start + 3)
}

/// Markdown whose lines end where somebody ended them. By itself it writes them on in one line, for programs that break
/// long lines to fit a width. In such a text nothing changes.
pub fn with_line_ends(text: &str) -> Cow<'_, str> {
    if is_broken_to_fit(text) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 32);
    let mut lines = outside_code(text).peekable();
    while let Some((line, is_code)) = lines.next() {
        let words = line.trim_end_matches('\n');
        let next = lines.peek().map_or("", |(next, _)| next.trim());
        let goes_on = next.starts_with('>') || !begins_something(next);
        out += words;
        if !is_code && goes_on && !words.trim().is_empty() && !words.ends_with("  ") && !words.ends_with('\\') {
            out += "  ";
        }
        out += &line[words.len()..];
    }
    Cow::Owned(out)
}

/// Whether most lines within paragraphs end because the next word had no room. One such line says nothing.
fn is_broken_to_fit(text: &str) -> bool {
    let lines: Vec<(&str, bool)> = outside_code(text).collect();
    let within = lines.windows(2).filter_map(|pair| {
        let [(line, false), (next, false)] = pair else { return None };
        let (line, next) = (line.trim_end(), next.trim());
        let is_text = !line.starts_with(['#', '|', '<']) && !line.trim().is_empty();
        let length = line.chars().count();
        (is_text && !begins_something(next) && length <= WIDEST).then(|| {
            let word = next.split_whitespace().next().unwrap_or_default();
            (length, length + 1 + word.chars().count())
        })
    });
    let within: Vec<(usize, usize)> = within.collect();
    let width = within.iter().map(|(length, _)| *length).max().unwrap_or_default();
    let full = within.iter().filter(|(_, with_next)| *with_next > width).count();
    within.len() > 1 && width >= NARROWEST && full * 3 >= within.len() * 2
}

/// Programs break lines somewhere between these, in letters.
const NARROWEST: usize = 60;
const WIDEST: usize = 130;

/// Whether a line of Markdown is no more of the paragraph before it.
fn begins_something(line: &str) -> bool {
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let is_numbered = number.len() < line.len() && number.starts_with(['.', ')']);
    line.is_empty()
        || is_numbered
        || line.starts_with(['#', '>', '|', '<'])
        || ["- ", "* ", "+ ", "```", "~~~", "---", "===", "$$"].iter().any(|sign| line.starts_with(sign))
}

/// Every line with its end, and whether it is code.
fn outside_code(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut fence: Option<&str> = None;
    text.split_inclusive('\n').map(move |line| {
        let words = line.trim();
        let sign = ["```", "~~~"].into_iter().find(|sign| words.starts_with(sign));
        let was_code = fence.is_some();
        match (fence, sign) {
            (None, Some(sign)) => fence = Some(sign),
            (Some(open), Some(sign)) if open == sign => fence = None,
            _ => {}
        }
        (line, was_code || sign.is_some())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_go_back_the_way_they_came() {
        for text in ["", "a\nb", "a\r\nb\r\n", "\u{feff}a\r\nb", "a\r\nb\nc", "Blåbær ✓"] {
            let (read, form) = read(text.as_bytes()).unwrap();
            assert_eq!(written(&read, form), text.as_bytes(), "{text:?}");
        }
        assert_eq!(read(b"a\r\nb").unwrap().0, "a\nb");
    }

    #[test]
    fn old_programs_wrote_differently() {
        assert_eq!(read(b"Bl\xe5b\xe6r \x80").unwrap().0, "Blåbær €");
        assert_eq!(read(b"\xff\xfeH\0i\0").unwrap().0, "Hi");
        assert_eq!(read(b"PK\x03\x04\0\0"), None);
    }

    #[test]
    fn a_box_is_found_again() {
        let text = "Cost \\(5\\)\n- [ ] Tent\n- [x] Map";
        let drawn = "Cost $5$\n- [ ] Tent\n- [x] Map";
        let at = drawn.find("[x]").unwrap();
        let found = same_box(text, drawn, at..at + 3).unwrap();
        assert_eq!(&text[found.clone()], "[x]");
        assert_eq!(found.start, text.find("[x]").unwrap());
        assert_eq!(same_box("no list", drawn, at..at + 3), None);
    }

    #[test]
    fn code_has_a_language() {
        let names = ["a.rs", "Notes.TXT", "README", "Makefile", "list.md", "x.json"].map(language_of);
        assert_eq!(names, [Some("rs"), None, None, Some("Makefile"), Some("md"), Some("json")]);
    }

    #[test]
    fn lines_end_where_somebody_ended_them() {
        let letter =
            "Dear grandma,\nthank you for the skis, they are the best present that I got this Christmas!\n\nHugs,\nLeo";
        let drawn = "Dear grandma,  \nthank you for the skis, they are the best present that I got this Christmas!\n\nHugs,  \nLeo";
        assert_eq!(with_line_ends(letter), drawn);
        // What was given back is as it should be already.
        assert_eq!(with_line_ends(drawn), drawn);
        assert_eq!(with_line_ends("```\na\nb\n```\nc\nd"), "```\na\nb\n```\nc  \nd");
        assert_eq!(with_line_ends("# Party\n- [ ] milk\n- [x] eggs\n"), "# Party\n- [ ] milk\n- [x] eggs\n");
    }

    #[test]
    fn a_text_that_a_program_broke_stays_as_it_is() {
        let words =
            "Everything in this house has a place and a time and somebody who looks after it when nobody else does";
        for width in [72, 80, 120] {
            let mut text = String::from("# Rules\n\n- one\n- two\n\n");
            let mut length = 0;
            for word in words.split(' ').cycle().take(120) {
                let is_full = length + 1 + word.len() > width;
                text += if length == 0 {
                    ""
                } else if is_full {
                    "\n"
                } else {
                    " "
                };
                length = if is_full || length == 0 { word.len() } else { length + 1 + word.len() };
                text += word;
            }
            assert_eq!(with_line_ends(&text), text, "{width}");
        }
    }
}
