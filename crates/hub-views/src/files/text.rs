//! How a text is written in its file, and what is in it.

use std::ops::Range;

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
}
