//! What the pages are about. The family can have a page about Leo, his parents one more that only they see, and somebody one
//! for themselves. In an app, that is one page with several parts, and each part says who can see it.

use std::collections::HashMap;

use hub_protocol::{
    Audience,
    wiki::{AppliesTo, WikiCard},
};
use hub_words::search_key;
use uuid::Uuid;

/// The pages about one thing. Whatever most people can see comes first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    main: WikiCard,
    others: Vec<WikiCard>,
}

/// Pages about the same have the same one.
#[derive(PartialEq, Eq, Hash)]
enum About {
    Person(Uuid),
    Task(AppliesTo),
    /// What the assistant always follows, by its name.
    Always(String),
    /// Two skills with the same name are two skills, and each can be turned off.
    Itself(Uuid),
    Thing(String, String),
}

impl About {
    fn of(card: &WikiCard, person: &impl Fn(&str) -> Option<Uuid>) -> Self {
        match (&card.applies_to, person(&card.name)) {
            (Some(topic @ AppliesTo::Topic(_)), _) => Self::Task(topic.clone()),
            (Some(AppliesTo::Everything), _) => Self::Always(search_key(&card.name)),
            (Some(_), _) => Self::Itself(card.id),
            (None, Some(person)) => Self::Person(person),
            (None, None) => Self::Thing(search_key(&card.folder), search_key(&card.name)),
        }
    }
}

impl Subject {
    /// A page that is alone, or of which nothing else is known yet.
    pub fn alone(card: WikiCard) -> Self {
        Self { main: card, others: Vec::new() }
    }

    /// The one that gives the whole page its name, its picture and its place.
    pub fn main(&self) -> &WikiCard {
        &self.main
    }

    pub fn parts(&self) -> impl Iterator<Item = &WikiCard> {
        std::iter::once(&self.main).chain(&self.others)
    }

    /// Those that fewer people can see.
    pub fn others(&self) -> &[WikiCard] {
        &self.others
    }

    pub fn has(&self, of: Audience, id: Uuid) -> bool {
        self.parts().any(|card| card.of == of && card.id == id)
    }

    /// See [`AppliesTo::tells_the_assistant`].
    pub fn tells_the_assistant(&self) -> bool {
        self.main.tells_the_assistant()
    }

    /// How many lines somebody has to decide about.
    pub fn open(&self) -> u32 {
        self.parts().map(|card| card.open).sum()
    }
}

/// In the order of the cards that come first. `person` knows whose name something is.
pub fn put_together(cards: &[WikiCard], person: impl Fn(&str) -> Option<Uuid>) -> Vec<Subject> {
    let mut all: Vec<Vec<&WikiCard>> = Vec::new();
    let mut known: HashMap<About, usize> = HashMap::new();
    for card in cards {
        let at = *known.entry(About::of(card, &person)).or_insert(all.len());
        match all.get_mut(at) {
            // A wiki has one page about something. Another one there is about something else, whatever it is called.
            Some(parts) if parts.iter().all(|part| part.of != card.of) => parts.push(card),
            _ => all.push(vec![card]),
        }
    }
    let how_few = |card: &WikiCard| match card.of {
        Audience::Home => 0,
        Audience::Circle(_) => 1,
        Audience::Private => 2,
    };
    let together = all.into_iter().filter_map(|mut parts| {
        parts.sort_by_cached_key(|card| (how_few(card), search_key(&card.name)));
        let mut parts = parts.into_iter().cloned();
        Some(Subject { main: parts.next()?, others: parts.collect() })
    });
    together.collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use hub_protocol::wiki::Topic;
    use jiff::Timestamp;

    use super::*;

    pub fn card(of: Audience, folder: &str, name: &str) -> WikiCard {
        WikiCard {
            of,
            id: Uuid::now_v7(),
            folder: folder.into(),
            name: name.into(),
            about: "What we know about it".into(),
            changed_at: Timestamp::UNIX_EPOCH,
            changed_by: None,
            always: false,
            applies_to: None,
            lines: 1,
            open: 0,
        }
    }

    #[test]
    fn a_skill_stands_for_itself() {
        let about = |applies_to, of, name| WikiCard { applies_to: Some(applies_to), ..card(of, "Instructions", name) };
        let cards = [
            about(AppliesTo::WhenItFits, Audience::Home, "Letters"),
            about(AppliesTo::Never, Audience::Private, "Letters"),
            card(Audience::Private, "Instructions", "Letters"),
            about(AppliesTo::Everything, Audience::Home, "General"),
            about(AppliesTo::Everything, Audience::Private, "General"),
            card(Audience::Private, "Instructions", "General"),
        ];
        let all = put_together(&cards, |_| None);
        let parts: Vec<_> = all.iter().map(|one| (one.parts().count(), one.tells_the_assistant())).collect();
        assert_eq!(parts, [(1, true), (1, true), (1, false), (2, true), (1, false)]);
    }

    #[test]
    fn pages_about_the_same_are_one() {
        let parents = Audience::Circle(Uuid::from_u128(1));
        let mail = |of, name: &str| WikiCard { applies_to: Some(Topic::mail().into()), ..card(of, "", name) };
        let cards = [
            card(Audience::Private, "People", "Leo"),
            card(parents, "Family", "Leo Berg"),
            card(Audience::Home, "People", "Leo"),
            card(Audience::Home, "House", "Boiler"),
            card(Audience::Private, "house", "boiler"),
            // Two that only have the same name.
            card(Audience::Private, "Work", "Budget"),
            card(Audience::Home, "House", "Budget"),
            mail(Audience::Private, "Mail"),
            card(Audience::Private, "", "Mail"),
            mail(Audience::Home, "How we want our mail"),
        ];
        let leo = Uuid::from_u128(2);
        let all = put_together(&cards, |name| name.starts_with("Leo").then_some(leo));
        let names: Vec<Vec<(&str, Audience)>> =
            all.iter().map(|one| one.parts().map(|card| (card.name.as_str(), card.of)).collect()).collect();
        assert_eq!(
            names,
            [
                vec![("Leo", Audience::Home), ("Leo Berg", parents), ("Leo", Audience::Private)],
                vec![("Boiler", Audience::Home), ("boiler", Audience::Private)],
                vec![("Budget", Audience::Private)],
                vec![("Budget", Audience::Home)],
                vec![("How we want our mail", Audience::Home), ("Mail", Audience::Private)],
                vec![("Mail", Audience::Private)],
            ]
        );
        assert!(all[0].has(parents, cards[1].id) && !all[0].has(Audience::Home, cards[1].id));
    }
}
