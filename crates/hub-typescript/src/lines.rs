//! Where something in the code that runs was in the code that somebody wrote.

use serde::{Deserialize, Serialize};

/// Where each line begins, to go between offsets in bytes and lines with columns.
pub(crate) struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn of(text: &'a str) -> Self {
        let starts = [0].into_iter().chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();
        Self { text, starts }
    }

    /// The line and the column of an offset. Both begin with 0, and columns count like JavaScript does.
    pub fn place(&self, offset: usize) -> (u32, u32) {
        let line = self.starts.partition_point(|start| *start <= offset) - 1;
        let before = self.text.get(self.starts[line]..offset).unwrap_or_default();
        (line as u32, before.encode_utf16().count() as u32)
    }

    pub fn offset(&self, line: u32, column: u32) -> usize {
        let Some(start) = self.starts.get(line as usize) else { return self.text.len() };
        let mut left = column as usize;
        let letters = self.text[*start..].char_indices();
        let end = letters.take_while(|(_, letter)| {
            let is_before = left > 0 && *letter != '\n';
            left = left.saturating_sub(letter.len_utf16());
            is_before
        });
        end.last().map_or(*start, |(at, letter)| start + at + letter.len_utf8())
    }
}

/// Text that is put into the code, by the offset that it goes before.
#[derive(Default)]
pub(crate) struct Insertions(Vec<(usize, String)>);

impl Insertions {
    pub fn add(&mut self, at: u32, text: impl Into<String>) {
        self.0.push((at as usize, text.into()));
    }

    pub fn write(&mut self, code: &str) -> String {
        self.0.sort_by_key(|(at, _)| *at);
        let mut made = String::with_capacity(code.len() + self.0.iter().map(|(_, text)| text.len()).sum::<usize>());
        let mut from = 0;
        for (at, text) in &self.0 {
            made.push_str(&code[from..*at]);
            made.push_str(text);
            from = *at;
        }
        made.push_str(&code[from..]);
        made
    }

    /// Where an offset in the result was before.
    pub fn before(&self, offset: usize) -> usize {
        let mut added = 0;
        for (at, text) in &self.0 {
            if at + added >= offset {
                break;
            }
            // Something in the middle of the text is where that was put.
            added = (added + text.len()).min(offset - at);
        }
        offset - added
    }
}

/// For places in the code that runs, the places in the code that somebody wrote. They begin with 0 in here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Places(pub(crate) Vec<[u32; 4]>);

impl Places {
    /// The line and column in what somebody wrote. All of them begin with 1.
    pub fn written(&self, line: u32, column: u32) -> Option<(u32, u32)> {
        let to = [line.checked_sub(1)?, column.saturating_sub(1)];
        let next = self.0.partition_point(|[line, column, ..]| [*line, *column] <= to);
        let on_line = |index: &usize| self.0.get(*index).is_some_and(|[line, ..]| *line == to[0]);
        let index = next.checked_sub(1).filter(on_line).or(Some(next).filter(on_line))?;
        let [.., line, column] = self.0[index];
        Some((line + 1, column + 1))
    }

    /// Text from the engine, such as an error, with the places in what somebody wrote. `of` finds those of a file.
    pub fn in_words<'a>(text: &str, of: impl Fn(&str) -> Option<&'a Self>) -> String {
        const RULES: &str = "rules/";
        let mut made = String::with_capacity(text.len());
        let mut left = text;
        while let Some(at) = left.find(RULES) {
            made.push_str(&left[..at]);
            left = &left[at + RULES.len()..];
            let name = &left
                [..left.find(|letter: char| !letter.is_alphanumeric() && !"-_".contains(letter)).unwrap_or(left.len())];
            left = &left[name.len()..];
            let number = |text: &str| -> Option<(u32, usize)> {
                let digits = text.strip_prefix(':')?;
                let digits = &digits[..digits.find(|letter: char| !letter.is_ascii_digit()).unwrap_or(digits.len())];
                Some((digits.parse().ok()?, digits.len() + 1))
            };
            let place = number(left).and_then(|(line, long)| {
                let (column, more) = number(&left[long..]).unwrap_or((1, 0));
                Some((of(name)?.written(line, column)?, long + more))
            });
            made.push_str(name);
            if let Some(((line, column), long)) = place {
                made.push_str(&format!(":{line}:{column}"));
                left = &left[long..];
            }
        }
        made + left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_count_like_javascript() {
        let text = "a😀b\nö = 1\n";
        let lines = Lines::of(text);
        for (offset, _) in text.char_indices() {
            let (line, column) = lines.place(offset);
            assert_eq!(lines.offset(line, column), offset);
        }
        assert_eq!(lines.place("a😀".len()), (0, 3));
        assert_eq!(lines.offset(7, 0), text.len());
    }

    #[test]
    fn what_was_put_in_is_not_counted() {
        let mut some = Insertions::default();
        some.add(6, "(");
        some.add(7, ")");
        some.add(0, "import;");
        let made = some.write("await x;");
        assert_eq!(made, "import;await (x);");
        let before = |text: &str| some.before(made.find(text).unwrap());
        assert_eq!((before("await"), before("(x"), before("x)"), before(";\0".trim_end_matches('\0'))), (0, 6, 6, 0));
        assert_eq!(some.before(made.len()), 8);
    }

    #[test]
    fn errors_say_where_they_are_in_what_somebody_wrote() {
        let places = Places(vec![[0, 0, 4, 2], [0, 10, 6, 0], [2, 4, 8, 1]]);
        assert_eq!(places.written(1, 8), Some((5, 3)));
        assert_eq!(places.written(1, 11), Some((7, 1)));
        assert_eq!(places.written(3, 1), Some((9, 2)));
        assert_eq!(places.written(2, 1), None);
        let words = Places::in_words("Error: no\n    at f (rules/hall-2:1:11)\n    at (rules/x:9:9)", |name| {
            (name == "hall-2").then_some(&places)
        });
        assert_eq!(words, "Error: no\n    at f (hall-2:7:1)\n    at (x:9:9)");
    }
}
