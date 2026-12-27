//! Who sees a post and who likes it, in a few words.

use hub_protocol::Who;
use hub_words::listed;
use uuid::Uuid;

/// Everybody who sees it, in as few words as there is room for beside a time. `group` is what those at home are called if
/// that is not everyone.
pub fn homes_that_see(group: Option<&str>, names: &[String]) -> String {
    let here = group.unwrap_or("My home");
    match names {
        [] => group.unwrap_or("Only my home").into(),
        [one] => format!("{here} and {one}"),
        [one, other] => format!("{here}, {one} and {other}"),
        [one, rest @ ..] => format!("{here}, {one} and {} more", rest.len()),
    }
}

/// Everybody who likes something, in a sentence. `me` is whoever reads it.
pub fn lovers(hearts: &[Who], me: Uuid) -> String {
    /// More than this are only counted.
    const NAMED: usize = 3;
    let mut names: Vec<&str> = hearts.iter().map(|who| if who.id == me { "You" } else { who.name.as_str() }).collect();
    names.sort_by_key(|name| *name != "You");
    let love = if names.len() == 1 && names[0] != "You" { "likes this" } else { "like this" };
    let more = format!("{} others", (names.len() + 1).saturating_sub(NAMED));
    if names.len() > NAMED {
        names.truncate(NAMED - 1);
        names.push(&more);
    }
    if names.is_empty() { String::new() } else { format!("{} {love}", listed(&names)) }
}

/// The names of homes, such as `Kari's place and 2 other homes`.
pub fn homes_in_words(homes: &[String]) -> String {
    match homes {
        [] => String::new(),
        [home] => home.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, others @ ..] => format!("{first} and {} other homes", others.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_loves_it() {
        let who = |number: u128, name: &str| Who { id: Uuid::from_u128(number), name: name.into(), home: None };
        let all = [who(1, "Anna"), who(2, "Emil"), who(3, "Kari"), who(4, "Nils")];
        let me = Uuid::from_u128(2);
        assert_eq!(lovers(&all[..1], me), "Anna likes this");
        assert_eq!(lovers(&all[1..2], me), "You like this");
        assert_eq!(lovers(&all[..3], me), "You, Anna and Kari like this");
        assert_eq!(lovers(&all, me), "You, Anna and 2 others like this");
    }

    #[test]
    fn which_homes() {
        let homes = ["Kari's place", "The Nilsens", "Oma"].map(str::to_owned);
        assert_eq!(homes_in_words(&homes[..1]), "Kari's place");
        assert_eq!(homes_in_words(&homes), "Kari's place and 2 other homes");
    }

    #[test]
    fn many_homes_are_counted() {
        let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let names = |names: &[&str]| homes_that_see(None, &owned(names));
        assert_eq!(names(&[]), "Only my home");
        assert_eq!(names(&["The Hansens"]), "My home and The Hansens");
        assert_eq!(names(&["The Hansens", "Grandma", "Eva"]), "My home, The Hansens and 2 more");
        assert_eq!(homes_that_see(Some("Parents"), &[]), "Parents");
        assert_eq!(homes_that_see(Some("Parents"), &owned(&["Grandma"])), "Parents and Grandma");
    }
}
