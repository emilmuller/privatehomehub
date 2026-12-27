//! Which words are in a text, for the shelves and for questions alike.

use std::iter;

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

/// The words of a question. In “Mum's birthday”, the “s” is no word of its own, and it would be found in every text.
pub fn asked(text: &str) -> Vec<String> {
    let (mut bare, mut rest) = (String::with_capacity(text.len()), text);
    while let Some((before, after)) = rest.split_once(['\'', '’']) {
        let ending = after.strip_prefix(['s', 'S']).filter(|after| !after.starts_with(char::is_alphanumeric));
        bare.push_str(before);
        if ending.is_none() {
            bare.push('\'');
        }
        rest = ending.unwrap_or(after);
    }
    words(&(bare + rest))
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

/// Every run of at least so many letters in a word, but not the word itself.
pub fn parts(word: &str, shortest: usize) -> Vec<&str> {
    let ends: Vec<usize> = word.char_indices().map(|(at, _)| at).chain([word.len()]).collect();
    let from = |first: usize| ends.iter().skip(first + shortest).map(move |last| (first, *last));
    let all = (0..ends.len()).flat_map(from).map(|(first, last)| &word[ends[first]..last]);
    all.filter(|part| part.len() < word.len()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_words_are_found_in_long_ones() {
        let groups = |word| {
            let written = |group: Group| group.into_iter().filter(|letter| *letter != '\0').collect();
            groups(word).map(written).collect::<Vec<String>>()
        };
        assert_eq!(groups("hus"), ["_hus", "hus_"]);
        assert!(groups("sommerhus").contains(&"hus_".into()));
        assert!(groups("huset").contains(&"_hus".into()));
        assert_eq!(groups("i"), ["_i_"]);
        let long = groups("oppvaskmaskin");
        assert!(groups("vaskmaskin").iter().skip(1).all(|group| long.contains(group)));
    }

    #[test]
    fn a_word_has_parts() {
        assert_eq!(parts("bølgen", 5), ["bølge", "ølgen"]);
        assert_eq!(parts("hytta", 4), ["hytt", "ytta"]);
        assert!(parts("hus", 4).is_empty() && parts("huset", 5).is_empty());
    }

    #[test]
    fn words_are_simple() {
        assert_eq!(words("Kjøleskap, ÅPENT 1 234,50 kr"), ["kjoleskap", "apent", "1234", "50", "kr"]);
    }

    #[test]
    fn whose_it_is_is_no_word() {
        assert_eq!(asked("Mum's birthday"), ["mum", "birthday"]);
        assert_eq!(asked("Leo’s"), ["leo"]);
        assert_eq!(asked("the 1990's songs"), ["the", "1990", "songs"]);
        assert_eq!(asked("Joe's sister's d'Or"), [words("Joe sister"), words("d'Or")].concat());
    }
}
