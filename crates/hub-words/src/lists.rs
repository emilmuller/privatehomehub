/// Such as `Alice, Bob and Leo`. Empty if there is nobody.
pub fn listed(names: impl IntoIterator<Item: AsRef<str>>) -> String {
    and(names).unwrap_or_default()
}

/// The same for many: `Alice, Bob and 4 others`.
pub fn listed_in_short(names: &[impl AsRef<str>]) -> String {
    match names {
        [first, second, others @ ..] if names.len() > 4 => {
            format!("{}, {} and {} others", first.as_ref(), second.as_ref(), others.len())
        }
        _ => listed(names),
    }
}

/// The same for where nobody is said in another way.
pub fn and(names: impl IntoIterator<Item: AsRef<str>>) -> Option<String> {
    joined(names, "and")
}

/// Such as `camera, microphone or speakers`, for what isn't there.
pub fn or(names: impl IntoIterator<Item: AsRef<str>>) -> Option<String> {
    joined(names, "or")
}

fn joined(names: impl IntoIterator<Item: AsRef<str>>, word: &str) -> Option<String> {
    let names: Vec<_> = names.into_iter().collect();
    let names: Vec<_> = names.iter().map(AsRef::as_ref).collect();
    match names[..] {
        [] => None,
        [one] => Some(one.to_owned()),
        [ref others @ .., last] => Some(format!("{} {word} {last}", others.join(", "))),
    }
}

/// Starts a text with a capital, for where it stands on its own.
pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

/// What a server or the hub said, as a sentence of its own.
pub fn sentence(words: &str) -> String {
    let words = words.trim();
    let end = if words.ends_with(['.', '!', '?', '…']) { "" } else { "." };
    format!("{}{end}", capital(words))
}

/// The beginning of a text on one line, such as `The dentist is on…`. It ends with a whole word unless that is a very long
/// one. A text that has no more letters than `most` stays as it is.
pub fn shortened(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((end, next)) = text.char_indices().nth(most) else { return text };
    let words = if next == ' ' { end } else { text[..end].rfind(' ').filter(|at| *at > end / 2).unwrap_or(end) };
    format!("{}…", text[..words].trim_end_matches([' ', ',', ';', ':', '.']))
}

/// The first letters of a text the way they are, such as of a line of code. A text that has no more than `most` stays as it
/// is.
pub fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_reads_like_people_talk() {
        assert_eq!(listed(["Alice", "Bob", "Leo"]), "Alice, Bob and Leo");
        assert_eq!(listed(&["Alice".to_owned(), "Bob".to_owned()]), "Alice and Bob");
        assert_eq!(listed(["Alice"].iter()), "Alice");
        assert_eq!(listed([""; 0]), "");
        assert_eq!(or(["camera", "microphone", "speakers"]).as_deref(), Some("camera, microphone or speakers"));
        let names = ["Alice", "Bob", "Leo", "Emma", "Rose"];
        assert_eq!(listed_in_short(&names[..2]), "Alice and Bob");
        assert_eq!(listed_in_short(&names[..4]), "Alice, Bob, Leo and Emma");
        assert_eq!(listed_in_short(&names), "Alice, Bob and 3 others");
    }

    #[test]
    fn a_text_begins_with_a_capital() {
        assert_eq!(["", "æble", "Yes", "3 photos"].map(capital).join("|"), "|Æble|Yes|3 photos");
    }

    #[test]
    fn what_a_server_said_is_a_sentence() {
        assert_eq!(sentence("the server can't be reached"), "The server can't be reached.");
        assert_eq!(sentence("Your sign-in expired."), "Your sign-in expired.");
    }

    #[test]
    fn a_short_text_ends_with_a_word() {
        assert_eq!(shortened(" The dentist\n is on Tuesday. ", 40), "The dentist is on Tuesday.");
        assert_eq!(shortened("The dentist is, on Tuesday", 17), "The dentist is…");
        assert_eq!(shortened("The dentist is on Tuesday", 17), "The dentist is on…");
        assert_eq!(shortened(&"å".repeat(61), 60), "å".repeat(60) + "…");
        assert_eq!(shortened("", 3), "");
        assert_eq!(cut("let a  = 1;", 7), "let a…");
        assert_eq!(cut("let a  = 1;", 11), "let a  = 1;");
    }
}
