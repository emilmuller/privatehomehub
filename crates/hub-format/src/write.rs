//! What a click on a button does to a text, so that nobody has to know the signs.

use std::ops::Range;

use crate::signs::{Look, Piece, list_sign, looks, quote_sign, ready};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Bold,
    Italic,
    Struck,
    Bullets,
    Numbers,
    Quote,
}

/// Something to put in the place of a part of a text, in bytes, and what is selected afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selected: Range<usize>,
}

impl Edit {
    pub fn done(&self, text: &str) -> String {
        [&text[..self.range.start], &self.text, &text[self.range.end..]].concat()
    }
}

impl Format {
    /// Whether what is selected has it already.
    pub fn is_on(self, text: &str, selected: &Range<usize>) -> bool {
        match self {
            Self::Bold | Self::Italic | Self::Struck => {
                let words = trimmed(text, word_at(text, selected.clone()));
                let all = looks(text);
                let covers = |at: usize| all.iter().any(|piece| self.is_in(&piece.look) && piece.range.contains(&at));
                if words.is_empty() {
                    // Between the signs that a click put there.
                    let signs = self.signs(false);
                    return text[..words.start].ends_with(signs) && text[words.end..].starts_with(signs);
                }
                covers(words.start) && covers(words.end - 1)
            }
            Self::Bullets | Self::Numbers | Self::Quote => {
                let mut lines = text[lines_of(text, selected)].split('\n').filter(|line| !line.trim().is_empty());
                let first = lines.next();
                first.is_some_and(|line| self.sign_of(line).is_some()) && lines.all(|line| self.sign_of(line).is_some())
            }
        }
    }

    /// Gives it to what is selected or takes it away. Without a selection it is for the word there.
    pub fn apply(self, text: &str, selected: Range<usize>) -> Edit {
        match self {
            Self::Bold | Self::Italic | Self::Struck => self.on_words(text, selected),
            Self::Bullets | Self::Numbers | Self::Quote => self.on_lines(text, &selected),
        }
    }

    fn is_in(self, look: &Look) -> bool {
        match self {
            Self::Bold => look.bold,
            Self::Italic => look.italic,
            Self::Struck => look.struck,
            _ => false,
        }
    }

    fn signs(self, is_in_a_word: bool) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic if is_in_a_word => "*",
            Self::Italic => "_",
            _ => "~~",
        }
    }

    /// Where the words of a line begin, if it has this sign.
    fn sign_of(self, line: &str) -> Option<usize> {
        match self {
            Self::Quote => quote_sign(line),
            Self::Bullets => list_sign(line).filter(|(number, _)| number.is_none()).map(|(_, end)| end),
            _ => list_sign(line).filter(|(number, _)| number.is_some()).map(|(_, end)| end),
        }
    }

    fn on_words(self, text: &str, selected: Range<usize>) -> Edit {
        let was_on = self.is_on(text, &selected);
        let words = trimmed(text, word_at(text, selected.clone()));
        if was_on {
            return self.off(text, words, &selected);
        }
        let is_joined = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let is_in_a_word =
            is_joined(text[..words.start].chars().next_back()) || is_joined(text[words.end..].chars().next());
        let sign = self.signs(is_in_a_word);
        // Nothing can be bold across lines, so each of them is by itself.
        let mut out = String::new();
        for (at, line) in text[words.clone()].split('\n').enumerate() {
            if at > 0 {
                out.push('\n');
            }
            let begin = quote_sign(line).or(list_sign(line).map(|(_, end)| end)).unwrap_or(0);
            let (front, rest) = line.split_at(begin);
            let inside = rest.trim();
            out += front;
            if inside.is_empty() && words.is_empty() {
                out += &format!("{sign}{sign}");
            } else if inside.is_empty() {
                out += rest;
            } else {
                let indent = rest.len() - rest.trim_start().len();
                out += &format!("{}{sign}{inside}{sign}{}", &rest[..indent], &rest[indent + inside.len()..]);
            }
        }
        let selected = match selected.is_empty() {
            true => selected.start + sign.len()..selected.start + sign.len(),
            false => words.start..words.start + out.len(),
        };
        Edit { range: words, text: out, selected }
    }

    fn off(self, text: &str, words: Range<usize>, selected: &Range<usize>) -> Edit {
        if words.is_empty() {
            let sign = self.signs(false).len();
            let start = words.start - sign;
            return Edit { range: start..words.end + sign, text: String::new(), selected: start..start };
        }
        let signs = match self {
            Self::Bold => &["**", "__"][..],
            Self::Italic => &["_", "*"],
            _ => &["~~"],
        };
        let mut pieces = looks(text);
        pieces.retain(|piece| self.is_in(&piece.look));
        // Everything that has it together with these words.
        let mut range = words;
        for piece in pieces.iter().rev().filter(|piece| piece.range.start < selected.start) {
            if piece.range.end >= range.start {
                range.start = range.start.min(piece.range.start);
            }
        }
        for piece in &pieces {
            if piece.range.start <= range.end {
                range.end = range.end.max(piece.range.end);
            }
        }
        let mut out = String::new();
        let mut at = range.start;
        let mut taken_before = 0;
        for Piece { look, range: sign } in pieces {
            if look.sign && sign.start >= range.start && sign.end <= range.end && signs.contains(&&text[sign.clone()]) {
                out += &text[at..sign.start];
                at = sign.end;
                if sign.end <= selected.start {
                    taken_before += sign.len();
                }
            }
        }
        out += &text[at..range.end];
        let selected = match selected.is_empty() {
            true => selected.start - taken_before..selected.start - taken_before,
            false => range.start..range.start + out.len(),
        };
        Edit { range, text: out, selected }
    }

    fn on_lines(self, text: &str, selected: &Range<usize>) -> Edit {
        let range = lines_of(text, selected);
        let was_on = self.is_on(text, selected);
        let is_alone = !text[range.clone()].contains('\n');
        let mut number = 0;
        let mut lines = Vec::new();
        for line in text[range.clone()].split('\n') {
            // An empty line between others stays one, and an empty line alone is where a list begins.
            if line.trim().is_empty() && !is_alone {
                lines.push(line.to_owned());
                continue;
            }
            number += 1;
            let known = list_sign(line).map(|(_, end)| end).filter(|_| self != Self::Quote);
            let words = &line[self.sign_of(line).or(known).unwrap_or(0)..];
            lines.push(match self {
                _ if was_on => words.to_owned(),
                Self::Bullets => format!("- {words}"),
                Self::Numbers => format!("{number}. {words}"),
                _ => format!("> {words}"),
            });
        }
        let out = lines.join("\n");
        let end = range.start + out.len();
        let selected = match selected.is_empty() {
            // As far from the end of the line as before.
            true => {
                let at = end - (range.end - selected.end).min(out.len());
                at..at
            }
            false => range.start..end,
        };
        Edit { range, text: out, selected }
    }
}

/// Puts words that lead somewhere in the place of `range`. People write addresses in their own way.
pub fn link(range: Range<usize>, words: &str, address: &str) -> Edit {
    let address = address.trim();
    let is_whole = address.contains("://") || address.starts_with("mailto:");
    let begin = match address.contains('@') && !address.contains('/') {
        _ if is_whole => "",
        true => "mailto:",
        false => "https://",
    };
    let address = format!("{begin}{address}").replace(' ', "%20").replace('(', "%28").replace(')', "%29");
    let words = words.trim().replace(['[', ']', '\n'], " ");
    let text = if words.is_empty() || words == address { address } else { format!("[{words}]({address})") };
    let end = range.start + text.len();
    Edit { range, text, selected: end..end }
}

/// The word there if nothing is selected.
fn word_at(text: &str, selected: Range<usize>) -> Range<usize> {
    if !selected.is_empty() {
        return selected;
    }
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '-');
    let (left, right) = text.split_at(selected.start);
    let start = left.trim_end_matches(is_word).len();
    let end = selected.end + right.len() - right.trim_start_matches(is_word).len();
    // Right before or after a word means what comes next.
    if start == selected.start || end == selected.end { selected } else { start..end }
}

fn trimmed(text: &str, range: Range<usize>) -> Range<usize> {
    let words = &text[range.clone()];
    if words.trim().is_empty() {
        return range.start..range.start;
    }
    let start = range.start + words.len() - words.trim_start().len();
    start..start + words.trim().len()
}

/// The whole lines that something is in.
fn lines_of(text: &str, selected: &Range<usize>) -> Range<usize> {
    let start = text[..selected.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[selected.end..].find('\n').map_or(text.len(), |at| selected.end + at);
    start..end
}

/// After somebody began a new line at `at`: a list goes on with its next line, and ends with one that stayed empty.
pub fn go_on(text: &str, at: usize) -> Option<Edit> {
    let before = text[..at].strip_suffix('\n')?;
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = &before[start..];
    let (sign, end) = match (list_sign(line), quote_sign(line)) {
        (_, Some(end)) => ("> ".to_owned(), end),
        (Some((number, end)), _) => {
            // Whether it is one at all depends on what is above it.
            if number.is_some() && ready(before).0.lines().last().is_some_and(|line| line.contains('\\')) {
                return None;
            }
            let indent = &line[..line.len() - line.trim_start().len()];
            let sign = match number {
                Some(number) => format!("{}{} ", number + 1, &line[end - 2..end - 1]),
                None => line[indent.len()..end].to_owned(),
            };
            (format!("{indent}{sign}"), end)
        }
        _ => return None,
    };
    Some(match line[end..].trim().is_empty() {
        true => Edit { range: start..at, text: String::new(), selected: start..start },
        false => Edit { range: at..at, selected: at + sign.len()..at + sign.len(), text: sign },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with `|` around what is selected.
    fn read(text: &str) -> (String, Range<usize>) {
        let first = text.find('|').unwrap();
        let rest = text.replacen('|', "", 1);
        match rest.find('|') {
            Some(last) => (rest.replacen('|', "", 1), first..last),
            None => (rest, first..first),
        }
    }

    fn shown(text: &str, edit: &Edit) -> String {
        let mut done = edit.done(text);
        done.insert(edit.selected.end, '|');
        if !edit.selected.is_empty() {
            done.insert(edit.selected.start, '|');
        }
        done
    }

    fn after(format: Format, text: &str) -> String {
        let (text, selected) = read(text);
        shown(&text, &format.apply(&text, selected))
    }

    #[test]
    fn words_get_a_format_and_lose_it() {
        for (format, before, now) in [
            (Format::Bold, "Oh |no| that", "Oh |**no**| that"),
            (Format::Bold, "Oh |no | that", "Oh |**no**|  that"),
            (Format::Italic, "Oh n|ø that", "Oh _n|ø_ that"),
            (Format::Italic, "so|me|thing", "so|*me*|thing"),
            (Format::Struck, "|a\n- b|", "|~~a~~\n- ~~b~~|"),
            (Format::Bold, "Hi |", "Hi **|**"),
        ] {
            assert_eq!(after(format, before), now);
        }
        for (format, before, now) in [
            (Format::Bold, "Oh |**no**| that", "Oh |no| that"),
            (Format::Bold, "Oh **|no|** that", "Oh |no| that"),
            (Format::Bold, "Oh **n|o** that", "Oh n|o that"),
            (Format::Bold, "Hi **|**", "Hi |"),
            (Format::Italic, "**|_a_|**", "**|a|**"),
            (Format::Bold, "**_|a|_**", "|_a_|"),
        ] {
            assert_eq!(after(format, before), now);
        }
    }

    #[test]
    fn lines_become_lists_and_quotes() {
        for (format, before, now) in [
            (Format::Bullets, "|a\n\nb|", "|- a\n\n- b|"),
            (Format::Numbers, "x\n|- a\n- b|\ny", "x\n|1. a\n2. b|\ny"),
            (Format::Numbers, "|1. a\n2. b|", "|a\nb|"),
            (Format::Quote, "he|llo", "> he|llo"),
            (Format::Quote, "> he|llo", "he|llo"),
            (Format::Bullets, "|", "- |"),
        ] {
            assert_eq!(after(format, before), now);
        }
    }

    #[test]
    fn the_buttons_know_what_is_on() {
        let is_on = |format: Format, text: &str| {
            let (text, selected) = read(text);
            format.is_on(&text, &selected)
        };
        assert!(is_on(Format::Bold, "a **b|c**") && !is_on(Format::Italic, "a **b|c**"));
        assert!(!is_on(Format::Bold, "|a **b**|"));
        assert!(is_on(Format::Bullets, "- a\n- |b") && !is_on(Format::Numbers, "- |b"));
        assert!(!is_on(Format::Quote, "|"));
    }

    #[test]
    fn links_take_addresses_as_people_write_them() {
        assert_eq!(
            link(0..0, "Our school", "school.example/a (b)").text,
            "[Our school](https://school.example/a%20%28b%29)"
        );
        assert_eq!(link(0..0, "me", "kim@a.example").text, "[me](mailto:kim@a.example)");
        assert_eq!(link(0..0, "", "http://a.example").text, "http://a.example");
    }

    #[test]
    fn a_list_goes_on_and_ends() {
        let next = |text: &str| {
            let (text, selected) = read(text);
            go_on(&text, selected.start).map(|edit| shown(&text, &edit))
        };
        assert_eq!(next("- a\n|").unwrap(), "- a\n- |");
        assert_eq!(next("1. a\n2. b\n|\nx").unwrap(), "1. a\n2. b\n3. |\nx");
        assert_eq!(next("- a\n- \n|").unwrap(), "- a\n|");
        assert_eq!(next("> a\n|").unwrap(), "> a\n> |");
        assert_eq!(next("24. desember\n|"), None);
        assert_eq!(next("a\n|"), None);
    }
}
