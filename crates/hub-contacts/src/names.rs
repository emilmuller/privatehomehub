//! Whom a text names.

use std::{cmp::Reverse, collections::HashSet};

use uuid::Uuid;

/// The words of a text in small letters, each once.
pub fn words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase);
    words.filter(|word| seen.insert(word.clone())).collect()
}

/// Finds the people whom these words name, by their full or first name. Returns everyone each name can stand for, and the
/// words that are not names.
pub fn named(text: &[String], names: &[(Uuid, String)]) -> (Vec<Vec<Uuid>>, Vec<String>) {
    // How many words of the text name this person.
    let matching = |name: &[String]| match name.iter().take_while(|word| text.contains(word)).count() {
        all if all == name.len() => all,
        0 => 0,
        _ => 1,
    };
    let mut named: Vec<(Vec<String>, Uuid)> = names
        .iter()
        .map(|(id, name)| (words(name), *id))
        .filter_map(|(mut name, id)| {
            name.truncate(matching(&name));
            (!name.is_empty()).then_some((name, id))
        })
        .collect();
    // "Anna Berg" means her, and not every Anna.
    named.sort_by_key(|(name, _)| Reverse(name.len()));
    let mut groups: Vec<(Vec<String>, Vec<Uuid>)> = Vec::new();
    for (name, id) in named {
        match groups.iter_mut().find(|(other, _)| name.iter().any(|word| other.contains(word))) {
            Some((other, same)) if *other == name => same.push(id),
            Some(_) => {}
            None => groups.push((name, vec![id])),
        }
    }
    let rest = text.iter().filter(|word| !groups.iter().any(|(name, _)| name.contains(word))).cloned().collect();
    (groups.into_iter().map(|(_, same)| same).collect(), rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_a_search() {
        let [berg, holm, leo] = [1, 2, 3].map(Uuid::from_u128);
        let names = [(berg, "Anna Berg".into()), (holm, "Anna Holm".into()), (leo, "Leo".into())];
        let find = |text| named(&words(text), &names);
        assert_eq!(find("Anna, on the beach"), (vec![vec![berg, holm]], words("on the beach")));
        assert_eq!(find("anna berg and LEO"), (vec![vec![berg], vec![leo]], words("and")));
        assert_eq!(find("Leopard on a berg"), (vec![], words("leopard on a berg")));
    }
}
