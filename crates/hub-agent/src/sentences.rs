//! Where sentences end, as far as anybody can tell that from the signs alone.

use std::ops::Range;

/// A dot after one of these does not end anything.
const SHORT: &[&str] = &["dr", "mr", "mrs", "ms", "prof", "st", "tel", "ca", "approx"];

/// Nor after these if a number follows, as in “no. 4”.
const BEFORE_A_NUMBER: &[&str] = &["no", "nr", "kl"];

/// Where the first sentence ends, with its last sign. A new line ends one as well, and the dot in “Dr. Holm” or “11. januar”
/// ends none.
pub fn end_of_first(words: &str) -> usize {
    let line = &words[..words.find('\n').unwrap_or(words.len())];
    let ends = line.char_indices().filter(|(at, sign)| {
        matches!(sign, '.' | '!' | '?' | '…')
            && line[at + sign.len_utf8()..].starts_with(char::is_whitespace)
            && (*sign != '.' || !goes_on(&line[..*at], &line[at + 1..]))
    });
    ends.map(|(at, sign)| at + sign.len_utf8()).next().unwrap_or(line.len())
}

fn goes_on(before: &str, after: &str) -> bool {
    let word = before.rsplit(char::is_whitespace).next().unwrap_or_default();
    let word = word.trim_start_matches(|sign: char| !sign.is_alphanumeric()).to_lowercase();
    let after = after.trim_start();
    let comes_a_number = after.starts_with(|sign: char| sign.is_ascii_digit());
    let is_short = SHORT.contains(&&*word)
        || comes_a_number && BEFORE_A_NUMBER.contains(&&*word)
        || word.chars().count() == 1 && word.contains(char::is_alphabetic);
    // A day such as “11. januar”, and not the end of “It starts at 11. Bring a cake.”
    let is_a_day = || word.ends_with(|sign: char| sign.is_ascii_digit()) && after.starts_with(char::is_lowercase);
    is_short || is_a_day()
}

/// The places of all sentences in this part of a text, without the room between them.
pub fn of(text: &str, part: Range<usize>) -> Vec<Range<usize>> {
    let mut sentences = Vec::new();
    let mut at = part.start;
    loop {
        at += text[at..part.end].len() - text[at..part.end].trim_start().len();
        let rest = &text[at..part.end];
        if rest.is_empty() {
            return sentences;
        }
        let end = end_of_first(rest);
        sentences.push(at..at + rest[..end].trim_end().len());
        at += end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_divided_between_its_sentences() {
        let text = "Hi!\n\nLeo sees Dr. Holm on 11. januar at 14. Bring the form… Or not? It says “no. 4” ";
        let sentences: Vec<&str> = of(text, 0..text.len()).into_iter().map(|one| &text[one]).collect();
        let right = ["Hi!", "Leo sees Dr. Holm on 11. januar at 14.", "Bring the form…", "Or not?", "It says “no. 4”"];
        assert_eq!(sentences, right);
        assert_eq!(of("I said no. Bring it.", 0..20).len(), 2);
        assert!(of(" \n ", 0..3).is_empty());
        let inside = text.find("Leo").unwrap()..text.find(" Bring").unwrap();
        assert_eq!(of(text, inside.clone()), [inside]);
    }
}
