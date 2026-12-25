//! Which words are in a text, for the index and for questions alike.

use std::iter;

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

/// Letters that stand next to each other. A shorter word leaves room at the end, which is filled with zeros.
pub type Group = [char; GROUP];

/// Every four letters that stand next to each other in a word. The beginning and the end count as letters, so that short
/// words have groups as well: `hus` shares one with `sommerhus` and one with `huset`.
pub fn groups(word: &str) -> impl Iterator<Item = Group> {
    let mut letters = iter::once('_').chain(word.chars()).chain(iter::once('_')).fuse();
    let first: Group = std::array::from_fn(|_| letters.next().unwrap_or_default());
    let others = letters.scan(first, |group, letter| {
        group.rotate_left(1);
        group[GROUP - 1] = letter;
        Some(*group)
    });
    iter::once(first).chain(others)
}

/// The way it stands in the index.
pub fn written(group: Group) -> impl Iterator<Item = char> {
    group.into_iter().filter(|letter| *letter != '\0')
}

/// Gives tantivy whole words or groups of letters.
#[derive(Clone, Copy)]
pub struct Reader {
    pub in_groups: bool,
}

pub struct Tokens {
    in_groups: bool,
    text: String,
    /// Where the next word begins.
    at: usize,
    /// Those of the last word that are left, in the other direction.
    groups: Vec<Group>,
    token: Token,
}

impl Tokenizer for Reader {
    type TokenStream<'a> = Tokens;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> Tokens {
        let text = Folded::new(text).text;
        Tokens { in_groups: self.in_groups, text, at: 0, groups: Vec::new(), token: Token::default() }
    }
}

impl TokenStream for Tokens {
    fn advance(&mut self) -> bool {
        self.token.position = self.token.position.wrapping_add(1);
        self.token.text.clear();
        if let Some(group) = self.groups.pop() {
            self.token.text.extend(written(group));
            return true;
        }
        let rest = self.text[self.at..].trim_start_matches(' ');
        if rest.is_empty() {
            return false;
        }
        let word = rest.split(' ').next().unwrap_or(rest);
        self.at = self.text.len() - rest.len() + word.len();
        let word = cut(word);
        if self.in_groups {
            self.groups.extend(groups(word));
            self.groups.reverse();
            let first = self.groups.pop().unwrap_or_default();
            self.token.text.extend(written(first));
        } else {
            self.token.text.push_str(word);
        }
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
        let groups = |word| groups(word).map(|group| written(group).collect()).collect::<Vec<String>>();
        assert_eq!(groups("hus"), ["_hus", "hus_"]);
        assert!(groups("sommerhus").contains(&"hus_".into()));
        assert!(groups("huset").contains(&"_hus".into()));
        assert_eq!(groups("i"), ["_i_"]);
        let long = groups("oppvaskmaskin");
        assert!(groups("vaskmaskin").iter().skip(1).all(|group| long.contains(group)));
    }

    #[test]
    fn the_index_gets_the_same_words() {
        let read = |in_groups| {
            let mut reader = Reader { in_groups };
            let mut stream = reader.token_stream("Et hus, på Ås");
            let mut all = Vec::new();
            while stream.advance() {
                all.push(stream.token().text.clone());
            }
            all
        };
        assert_eq!(read(false), ["et", "hus", "pa", "as"]);
        assert_eq!(read(true), ["_et_", "_hus", "hus_", "_pa_", "_as_"]);
    }

    #[test]
    fn words_are_simple() {
        assert_eq!(words("Kjøleskap, ÅPENT 1 234,50 kr"), ["kjoleskap", "apent", "1234", "50", "kr"]);
    }
}
