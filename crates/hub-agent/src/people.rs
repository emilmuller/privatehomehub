//! Who lives here and who looks after whom. The AI has that in mind in every conversation, because it decides who may
//! know something and whom to ask.

use hub_protocol::{PersonSummary, Role};
use jiff::{Unit, civil::Date};
use uuid::Uuid;

/// Whoever is younger counts as a child, also without an account.
const GROWN_UP: i16 = 18;

/// One line for each of them. Those with an account come first, because only they see anything here.
pub fn lines(people: &[PersonSummary], today: Date) -> Vec<String> {
    let (mut some, others): (Vec<_>, Vec<_>) = people.iter().partition(|one| one.account.is_some());
    some.extend(others);
    some.into_iter().map(|one| line(one, people, today)).collect()
}

fn line(one: &PersonSummary, people: &[PersonSummary], today: Date) -> String {
    let years = one.birthday.and_then(|born| age(born, today));
    let is_child = is_young(one, today);
    let mut about = Vec::new();
    match one.account.as_ref().map(|account| account.role) {
        None => about.push("no account".to_owned()),
        Some(Role::Owner) => about.push("owner of the hub".into()),
        Some(Role::Administrator) => about.push("administrator".into()),
        Some(Role::Member | Role::Child) => {}
    }
    if is_child {
        about.push(years.map_or_else(|| "child".into(), |years| format!("child, {years} years old")));
        if let Some(carers) = names(&one.carers, people) {
            about.push(format!("looked after by {carers}"));
        }
    }
    match about.is_empty() {
        true => format!("- {}", one.person.name),
        false => format!("- {}: {}", one.person.name, about.join(", ")),
    }
}

/// Whether the account is a child's, which others look after.
pub fn is_child(one: &PersonSummary) -> bool {
    one.account.as_ref().is_some_and(|account| account.role == Role::Child)
}

/// Whether others look after them, also without an account.
pub fn is_young(one: &PersonSummary, today: Date) -> bool {
    is_child(one) || one.birthday.and_then(|born| age(born, today)).is_some_and(|years| years < GROWN_UP)
}

/// Such as "Alice and Bob". Nothing if none of them is there.
pub fn names(ids: &[Uuid], people: &[PersonSummary]) -> Option<String> {
    let names: Vec<_> =
        people.iter().filter(|one| ids.contains(&one.person.id)).map(|one| one.person.name.clone()).collect();
    (!names.is_empty()).then(|| crate::groups::listed(&names))
}

pub fn age(born: Date, today: Date) -> Option<i16> {
    born.until((Unit::Year, today)).ok().map(|since| since.get_years()).filter(|years| *years >= 0)
}

#[cfg(test)]
pub mod tests {
    use hub_protocol::{Account, Person};
    use jiff::civil::date;

    use super::*;

    pub fn somebody(name: &str, role: Option<Role>, birthday: Option<Date>, carers: &[Uuid]) -> PersonSummary {
        PersonSummary {
            person: Person { id: Uuid::now_v7(), name: name.into() },
            account: role.map(|role| Account { username: name.to_lowercase(), role }),
            birthday,
            carers: carers.to_vec(),
            removed: None,
        }
    }

    #[test]
    fn it_says_who_lives_here_and_who_looks_after_whom() {
        let bob = somebody("Bob", Some(Role::Owner), Some(date(1985, 1, 1)), &[]);
        let alice = somebody("Alice", Some(Role::Administrator), None, &[]);
        let both = [bob.person.id, alice.person.id];
        let ben = somebody("Ben", None, Some(date(2024, 5, 3)), &both);
        let kari = somebody("Kari", None, None, &both[..1]);
        let leo = somebody("Leo", Some(Role::Child), None, &both);
        let rose = somebody("Rose", Some(Role::Member), None, &[]);
        let known = lines(&[alice, ben, bob, kari, leo, rose], date(2026, 12, 25));
        assert_eq!(
            known,
            [
                "- Alice: administrator",
                "- Bob: owner of the hub",
                "- Leo: child, looked after by Alice and Bob",
                "- Rose",
                "- Ben: no account, child, 2 years old, looked after by Alice and Bob",
                "- Kari: no account",
            ]
        );
    }
}
