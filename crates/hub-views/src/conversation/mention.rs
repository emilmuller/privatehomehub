//! Files of a folder that somebody means in a message: they type @ and a part of the name, and pick one.

use std::ops::Range;

use nucleo_matcher::{
    Config, Matcher,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

/// The @ before the cursor and what was typed after it. One in the middle of a word belongs to an address.
pub fn typed(text: &str, cursor: usize) -> Option<Range<usize>> {
    let before = text.get(..cursor)?;
    let start = before.rfind('@')?;
    (is_apart(text, start) && !before[start..].contains(char::is_whitespace)).then_some(start..cursor)
}

fn is_apart(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(|sign| sign.is_whitespace() || "([\"'".contains(sign))
}

/// The likeliest ones first, and no more than `most`. `files` are in the order that counts where nothing else does.
pub fn find(files: &[String], words: &str, most: usize) -> Vec<String> {
    let pattern = Pattern::new(words, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy);
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let found = pattern.match_list(files, &mut matcher);
    found.into_iter().take(most).map(|(file, _)| file.clone()).collect()
}

/// The folder it is in, and its name. Folders themselves end with a slash.
pub fn split(path: &str) -> (&str, &str) {
    let end = path.trim_end_matches('/').rfind('/').map_or(0, |at| at + 1);
    (path[..end].trim_end_matches('/'), &path[end..])
}

/// How a file stands in the text, which is what the AI reads.
pub fn in_text(path: &str) -> String {
    if path.contains(char::is_whitespace) { format!("@\"{path}\"") } else { format!("@{path}") }
}

/// The files that a text from another time mentions and that are still there, with their places in it.
pub fn mentioned(text: &str, is_there: impl Fn(&str) -> bool) -> Vec<(Range<usize>, &str)> {
    let found = text.match_indices('@').filter(|(at, _)| is_apart(text, *at)).filter_map(|(at, _)| {
        let rest = &text[at + 1..];
        let path = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next(),
            None => rest.split(char::is_whitespace).next(),
        };
        let path = path.filter(|path| !path.is_empty() && is_there(path))?;
        let written = in_text(path);
        text[at..].starts_with(&written).then(|| (at..at + written.len(), path))
    });
    found.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_at_sign_of_its_own_means_a_file() {
        let at = |text: &str| typed(text, text.len()).map(|range| text[range].to_owned());
        assert_eq!(at("Look at @src/ma"), Some("@src/ma".into()));
        assert_eq!(at("@"), Some("@".into()));
        assert_eq!((at("bob@home"), at("@money.py and")), (None, None));
        assert_eq!(typed("æ @a b", 5), Some(3..5));
        assert_eq!(typed("nothing", 3), None);
    }

    #[test]
    fn mentions_are_known_again() {
        let there = |path: &str| ["a.rs", "To do.txt"].contains(&path);
        let text = "See @a.rs and @\"To do.txt\", but not @b.rs or bob@a.rs @\"";
        let mentioned: Vec<_> = mentioned(text, there).into_iter().map(|(range, _)| &text[range]).collect();
        assert_eq!(mentioned, ["@a.rs", "@\"To do.txt\""]);
    }

    #[test]
    fn files_are_found_by_a_part_of_their_name() {
        let files = ["notes/money.md", "src/main.rs", "src/money.rs", "src/"].map(String::from);
        assert_eq!(find(&files, "", 9), files);
        assert_eq!(find(&files, "smon", 1)[0], "src/money.rs");
        assert_eq!(find(&files, "MAIN", 9), Vec::<String>::new());
        assert_eq!((split("src/"), split("a/b/c.rs"), split("c.rs")), (("", "src/"), ("a/b", "c.rs"), ("", "c.rs")));
        assert_eq!(in_text("To do.txt"), "@\"To do.txt\"");
    }
}
