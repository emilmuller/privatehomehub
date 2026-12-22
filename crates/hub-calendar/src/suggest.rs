//! Guesses which calendar a new event belongs in, from where the ones like it went before.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

/// An event that was added before.
#[derive(sqlx::FromRow)]
pub struct Before {
    pub calendar_id: Uuid,
    pub title: String,
    pub people: Vec<Uuid>,
}

/// How many of the closest events have a say.
const CLOSEST: usize = 7;
/// Less alike than this is a coincidence.
const ALIKE: f64 = 0.28;
/// The winner needs this part of the votes. Otherwise it is better not to guess.
const SURE: f64 = 0.6;

pub fn calendar(title: &str, people: &[Uuid], before: &[Before]) -> Option<Uuid> {
    let (wanted, people) = (words(title), people.iter().copied().collect::<HashSet<_>>());
    let known: Vec<_> = before.iter().map(|event| (event, words(&event.title))).collect();
    let mut used: HashMap<&str, usize> = HashMap::new();
    for word in known.iter().flat_map(|(_, words)| words) {
        *used.entry(word).or_default() += 1;
    }
    // A word that is in half of all titles says little, a rare one a lot.
    let weight = |word: &String| {
        let used = used.get(word.as_str()).copied().unwrap_or_default();
        // A new word says that this is something else, but not what.
        if used == 0 { 1. } else { ((known.len() + 1) as f64 / (used + 1) as f64).ln() + 0.5 }
    };
    let total = |words: &mut dyn Iterator<Item = &String>| words.map(weight).sum::<f64>();

    let mut closest: Vec<(f64, Uuid)> = known
        .iter()
        .map(|(event, words)| {
            let shared = total(&mut wanted.intersection(words));
            let all = total(&mut wanted.iter()) + total(&mut words.iter());
            let same_words = if all > 0. { 2. * shared / all } else { 0. };
            let there: HashSet<_> = event.people.iter().copied().collect();
            let same_people = match people.union(&there).count() {
                0 => 0.,
                all => people.intersection(&there).count() as f64 / all as f64,
            };
            (0.7 * same_words + 0.3 * same_people, event.calendar_id)
        })
        .filter(|(alike, _)| *alike >= ALIKE)
        .collect();
    closest.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    closest.truncate(CLOSEST);

    let mut votes: HashMap<Uuid, f64> = HashMap::new();
    for (alike, calendar) in &closest {
        // Being much alike counts for more than being many.
        *votes.entry(*calendar).or_default() += alike * alike;
    }
    let all: f64 = votes.values().sum();
    votes.into_iter().find(|(_, vote)| *vote >= SURE * all).map(|(calendar, _)| calendar)
}

fn words(title: &str) -> HashSet<String> {
    let words = title.split(|letter: char| !letter.is_alphanumeric()).filter(|word| word.chars().count() > 2);
    words.map(str::to_lowercase).filter(|word| !["the", "and", "for", "with"].contains(&word.as_str())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_what_the_family_did_before() {
        let [family, kids, work, leo, emma] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        let before = |calendar_id, title: &str, people: &[Uuid]| Before {
            calendar_id,
            title: title.into(),
            people: people.to_vec(),
        };
        let known = [
            before(family, "Pizza night", &[]),
            before(family, "Dinner with Rose", &[]),
            before(family, "Ice skating with Emma and Leo", &[emma, leo]),
            before(kids, "Swimming with Emma", &[emma]),
            before(kids, "Football with Leo", &[leo]),
            before(kids, "Dentist with Leo", &[leo]),
            before(work, "Team meeting", &[]),
            before(work, "Project deadline", &[]),
        ];
        let guess = |title, people: &[Uuid]| calendar(title, people, &known);
        assert_eq!(guess("Football cup", &[]), Some(kids));
        assert_eq!(guess("Haircut with Leo", &[leo]), Some(kids));
        assert_eq!(guess("Meeting about the budget", &[]), Some(work));
        assert_eq!(guess("dinner at Rose's", &[]), Some(family));
        assert_eq!(guess("Haircut", &[]), None);
        assert_eq!(calendar("Football", &[], &[]), None);
    }
}
