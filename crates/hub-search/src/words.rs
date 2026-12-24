//! Which words are in a text, for the index and for questions alike.

use tantivy::tokenizer::{Token, TokenStream, Tokenizer};

use crate::Folded;

/// How many letters are in a group. In German and Swedish, which build words like Norwegian does, groups of four find more
/// than stems do, and as much as words that were taken apart by hand.
const GROUP: usize = 4;

/// Nobody writes such words, but files contain them.
const LONGEST: usize = 60;

/// The words of a text in simple small letters.
pub fn words(text: &str) -> Vec<String> {
    let folded = Folded::new(text).text;
    folded.split(' ').filter(|word| !word.is_empty()).map(|word| cut(word).to_owned()).collect()
}

fn cut(word: &str) -> &str {
    &word[..word.floor_char_boundary(LONGEST)]
}

/// Every four letters that stand next to each other in a word. The beginning and the end count as letters, so that short
/// words have groups as well: `hus` shares one with `sommerhus` and one with `huset`.
pub fn groups(word: &str) -> Vec<String> {
    let letters: Vec<char> = std::iter::once('_').chain(word.chars()).chain(std::iter::once('_')).collect();
    if letters.len() <= GROUP {
        return vec![letters.into_iter().collect()];
    }
    letters.windows(GROUP).map(|group| group.iter().collect()).collect()
}

/// Gives tantivy whole words or groups of letters.
#[derive(Clone, Copy)]
pub struct Reader {
    pub in_groups: bool,
}

pub struct Tokens {
    all: std::vec::IntoIter<String>,
    token: Token,
}

impl Tokenizer for Reader {
    type TokenStream<'a> = Tokens;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> Tokens {
        let words = words(text);
        let all = if self.in_groups { words.iter().flat_map(|word| groups(word)).collect() } else { words };
        Tokens { all: all.into_iter(), token: Token::default() }
    }
}

impl TokenStream for Tokens {
    fn advance(&mut self) -> bool {
        let Some(text) = self.all.next() else { return false };
        self.token.text = text;
        self.token.position = self.token.position.wrapping_add(1);
        true
    }

    fn token(&self) -> &Token {
        &self.token
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_words_are_found_in_long_ones() {
        assert_eq!(groups("hus"), ["_hus", "hus_"]);
        assert!(groups("sommerhus").contains(&"hus_".into()));
        assert!(groups("huset").contains(&"_hus".into()));
        assert_eq!(groups("i"), ["_i_"]);
        let long = groups("oppvaskmaskin");
        assert!(groups("vaskmaskin").iter().skip(1).all(|group| long.contains(group)));
    }

    #[test]
    fn words_are_simple() {
        assert_eq!(words("Kjøleskap, ÅPENT 1 234,50 kr"), ["kjoleskap", "apent", "1234", "50", "kr"]);
    }
}
