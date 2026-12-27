//! Brings together what several people did to the same text at the same time. Nothing of it is lost, and nobody is asked.

use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

/// Something that somebody put in the place of some words, which can also be none.
#[derive(PartialEq)]
struct Change {
    gone: Range<usize>,
    new: String,
}

/// Both `mine` and `theirs` come from `before`. Returns the text with what each of them changed in it.
pub fn merge(before: &str, mine: &str, theirs: &str) -> String {
    if mine == before || mine == theirs {
        return theirs.to_owned();
    }
    if theirs == before {
        return mine.to_owned();
    }
    let words: Vec<&str> = words(before).collect();
    let (mine, theirs) = (changes(before, mine), changes(before, theirs));
    let mut is_gone = vec![false; words.len()];
    for change in mine.iter().chain(&theirs) {
        is_gone[change.gone.clone()].fill(true);
    }
    let (mut mine, mut theirs) = (mine.into_iter().peekable(), theirs.into_iter().peekable());
    let mut merged = String::with_capacity(before.len());
    for at in 0..=words.len() {
        let theirs = theirs.next_if(|change| change.gone.start == at);
        let mine = mine.next_if(|change| change.gone.start == at);
        // Both can have done the same, such as to tick something off.
        let is_same = mine == theirs;
        for change in theirs.into_iter().chain(mine.filter(|_| !is_same)) {
            merged.push_str(&change.new);
        }
        if words.get(at).is_some_and(|_| !is_gone[at]) {
            merged.push_str(words[at]);
        }
    }
    merged
}

/// In the order of the text, and never next to each other.
fn changes(before: &str, after: &str) -> Vec<Change> {
    let mut input = InternedInput::default();
    input.update_before(words(before));
    input.update_after(words(after));
    let new: Vec<&str> = words(after).collect();
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let all = diff.hunks().map(|hunk| Change {
        gone: hunk.before.start as usize..hunk.before.end as usize,
        new: new[hunk.after.start as usize..hunk.after.end as usize].concat(),
    });
    all.collect()
}

/// Everything in the text, piece by piece: words, and each sign and space on its own.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let end = match first.is_alphanumeric() {
            true => rest.find(|letter: char| !letter.is_alphanumeric()).unwrap_or(rest.len()),
            false => first.len_utf8(),
        };
        let (word, more) = rest.split_at(end);
        rest = more;
        Some(word)
    })
}

/// The part of `old` that is different in `new`, and what stands there instead.
pub fn difference<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let same = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
        pairs.take_while(|(one, other)| one == other).map(|(letter, _)| letter.len_utf8()).sum()
    };
    let start = same(&mut old.chars().zip(new.chars()));
    let end = same(&mut old[start..].chars().rev().zip(new[start..].chars().rev()));
    (start..old.len() - end, &new[start..new.len() - end])
}

/// Where somebody is in the text after this part of it got another length.
pub fn moved(at: usize, gone: &Range<usize>, new: usize) -> usize {
    match at {
        _ if at <= gone.start => at,
        _ if at >= gone.end => at - gone.len() + new,
        _ => gone.start + (at - gone.start).min(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_two_people_did_is_all_there() {
        let list = "- [ ] Socks\n- [ ] Tent\n- [ ] Map\n";
        let mine = "- [x] Socks\n- [ ] Tent\n- [ ] Map\n- [ ] Rope\n";
        let theirs = "- [ ] Warm socks\n- [x] Tent\n- [ ] Map\n";
        assert_eq!(merge(list, mine, theirs), "- [x] Warm socks\n- [x] Tent\n- [ ] Map\n- [ ] Rope\n");
        // Whoever is first does not matter for what is in it.
        assert_eq!(merge(list, theirs, mine), "- [x] Warm socks\n- [x] Tent\n- [ ] Map\n- [ ] Rope\n");
    }

    #[test]
    fn the_same_change_is_only_made_once() {
        assert_eq!(merge("[ ] Tent", "[x] Tent", "[x] Tent, red"), "[x] Tent, red");
        assert_eq!(merge("", "Hello", "Bye"), "ByeHello");
        assert_eq!(merge("same", "same", "other"), "other");
        assert_eq!(merge("same", "other", "same"), "other");
    }

    #[test]
    fn the_cursor_stays_where_it_was() {
        let (gone, new) = difference("ein Zelt für drei", "ein großes Zelt für drei");
        assert_eq!((gone.clone(), new), (4..4, "großes "));
        assert_eq!([0, 4, 9].map(|at| moved(at, &gone, new.len())), [0, 4, 9 + new.len()]);
        assert_eq!(difference("aaa", "aa"), (2..3, ""));
        assert_eq!(difference("å", "ä"), (0..2, "ä"));
        assert_eq!(moved(5, &(2..8), 1), 3);
    }
}
