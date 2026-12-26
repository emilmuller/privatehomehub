//! Texts the way they are compared: small letters without dots and rings, so that "Kjøleskap" is found by "kjoleskap", and
//! also if a photo was not sharp enough to see the line through the ø.

use std::{collections::BTreeSet, iter};

use unicode_normalization::char::{decompose_canonical, is_combining_mark};

/// Words with one space between them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Folded {
    pub text: String,
    /// Where each byte of it was in the original.
    at: Vec<usize>,
}

impl Folded {
    pub fn new(original: &str) -> Self {
        let mut folded = Self { text: String::with_capacity(original.len()), at: Vec::with_capacity(original.len()) };
        for (at, letter) in original.char_indices() {
            if letter.is_ascii() {
                folded.push(if letter.is_ascii_alphanumeric() { letter.to_ascii_lowercase() } else { ' ' }, at);
                continue;
            }
            if is_combining_mark(letter) {
                continue;
            }
            if !letter.is_alphanumeric() {
                folded.push(' ', at);
                continue;
            }
            for small in letter.to_lowercase() {
                match small {
                    'ø' => folded.push('o', at),
                    'æ' => {
                        folded.push('a', at);
                        folded.push('e', at);
                    }
                    'ß' => {
                        folded.push('s', at);
                        folded.push('s', at);
                    }
                    small => decompose_canonical(small, |part| {
                        if !is_combining_mark(part) {
                            folded.push(part, at);
                        }
                    }),
                }
            }
        }
        folded.tidy()
    }

    fn push(&mut self, letter: char, at: usize) {
        if letter == ' ' && (self.text.is_empty() || self.text.ends_with(' ')) {
            return;
        }
        self.text.push(letter);
        self.at.extend(iter::repeat_n(at, letter.len_utf8()));
    }

    /// Numbers are written in groups, or not, and a zero in a word is an O that was read from a picture.
    fn tidy(self) -> Self {
        let bytes = self.text.as_bytes();
        let is_digit = |at: Option<usize>| at.and_then(|at| bytes.get(at)).is_some_and(u8::is_ascii_digit);
        let is_letter =
            |at: Option<usize>| at.and_then(|at| bytes.get(at)).is_some_and(|b| !b" 0123456789".contains(b));
        let is_group = |at: usize| {
            is_digit(at.checked_sub(1)) && (1..4).all(|next| is_digit(Some(at + next))) && !is_digit(Some(at + 4))
        };
        let is_o = |at: usize| {
            let (before, after) = (at.checked_sub(1), Some(at + 1));
            (is_letter(before) || is_letter(after)) && !is_digit(before) && !is_digit(after)
        };
        let to_change = |(at, byte): (usize, &u8)| match byte {
            b' ' => is_group(at),
            b'0' => is_o(at),
            _ => false,
        };
        let Some(first) = bytes.iter().enumerate().position(to_change) else { return self.trimmed() };
        let mut tidy = Self { text: self.text[..first].to_owned(), at: self.at[..first].to_vec() };
        for (at, letter) in self.text[first..].char_indices().map(|(at, letter)| (first + at, letter)) {
            match letter {
                ' ' if is_group(at) => {}
                '0' if is_o(at) => tidy.push('o', self.at[at]),
                letter => tidy.push(letter, self.at[at]),
            }
        }
        tidy.trimmed()
    }

    fn trimmed(mut self) -> Self {
        self.text.truncate(self.text.trim_end().len());
        self.at.truncate(self.text.len());
        self
    }

    /// Where something in the folded text is in the original.
    pub fn original(&self, at: usize) -> usize {
        self.at.get(at).or(self.at.last()).copied().unwrap_or_default()
    }
}

/// Every three letters that stand next to each other in a word.
pub fn grams(folded: &str) -> Vec<i32> {
    let mut all = BTreeSet::new();
    for word in folded.split(' ') {
        let letters: Vec<char> = word.chars().collect();
        for three in letters.windows(3) {
            // Different letters may end up with the same number. Whoever asks looks at the text anyway.
            let number = three.iter().fold(0_u32, |all, &letter| all.wrapping_mul(1_031).wrapping_add(letter.into()));
            all.insert(number.cast_signed());
        }
    }
    all.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_becomes_simple() {
        let fold = |text| Folded::new(text).text;
        assert_eq!(fold("  Kjøleskap,  ÅPENT – Größe\næra"), "kjoleskap apent grosse aera");
        assert_eq!(fold("6 990,00 kr 1.234.567 den 14.03.2025"), "6990 00 kr 1234567 den 14 03 2025");
        assert_eq!(fold("0slo EL0N 10kg 0,5"), "oslo elon 10kg 0 5");
    }

    #[test]
    fn it_knows_where_things_were() {
        let text = "Blå: Kjøleskap";
        let folded = Folded::new(text);
        let at = folded.text.find("leskap").unwrap();
        assert_eq!(&text[folded.original(at)..], "leskap");
        assert_eq!(folded.original(999), text.len() - 1);
    }

    #[test]
    fn a_word_in_a_word_shares_its_letters() {
        let long = grams("oppvaskmaskin fra 2019");
        assert!(grams("vaskmaskin").iter().all(|gram| long.contains(gram)));
        assert!(!grams("torke").iter().all(|gram| long.contains(gram)));
    }
}
