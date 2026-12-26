/// Such as `Alice, Bob and Leo`. Empty if there is nobody.
pub fn listed(names: impl IntoIterator<Item: AsRef<str>>) -> String {
    and(names).unwrap_or_default()
}

/// The same for where nobody is said in another way.
pub fn and(names: impl IntoIterator<Item: AsRef<str>>) -> Option<String> {
    let names: Vec<_> = names.into_iter().collect();
    let names: Vec<_> = names.iter().map(AsRef::as_ref).collect();
    match names[..] {
        [] => None,
        [one] => Some(one.to_owned()),
        [ref others @ .., last] => Some(format!("{} and {last}", others.join(", "))),
    }
}

/// Starts a text with a capital, for where it stands on its own.
pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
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
    }

    #[test]
    fn a_text_begins_with_a_capital() {
        assert_eq!(["", "æble", "Yes", "3 photos"].map(capital).join("|"), "|Æble|Yes|3 photos");
    }
}
