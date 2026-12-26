//! Who at home is busy when on a day, for the widget: a row for each of them would leave little room for the faces, so
//! those with the same plans share one.

use hub_protocol::{Person, calendar::Look};

use super::{is_bar, plans::Plan};

/// Those who have the same on that day.
pub struct Row<'a> {
    pub people: Vec<&'a Person>,
    /// Nothing, for those without events. Of these there is one row, the last one.
    pub plans: Vec<&'a Plan>,
}

/// Whether it says when somebody is busy. Something for the whole day only does if it takes the time of somebody it names:
/// most of the others are about the day, such as when the bins are emptied.
pub fn takes_time(plan: &Plan) -> bool {
    let it = &plan.occurrence;
    !plan.is_mark && it.look == Look::Event && (!is_bar(it) || it.busy && !plan.whose.is_empty())
}

/// Everybody in one of the rows, in the order of `people`.
pub fn rows<'a>(people: &'a [Person], plans: &'a [Plan]) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = Vec::new();
    for person in people {
        let is_theirs = |plan: &&Plan| plan.whose.is_empty() || plan.whose.contains(&person.id);
        let its: Vec<&Plan> = plans.iter().filter(is_theirs).collect();
        let is_same = |row: &Row| {
            row.plans.len() == its.len() && row.plans.iter().zip(&its).all(|(one, other)| std::ptr::eq(*one, *other))
        };
        match rows.iter_mut().find(|row| is_same(row)) {
            Some(row) => row.people.push(person),
            None => rows.push(Row { people: vec![person], plans: its }),
        }
    }
    rows.sort_by_key(|row| row.plans.is_empty());
    rows
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::Occurrence;
    use uuid::Uuid;

    use super::*;
    use crate::calendar::ahead::tests::event;

    fn person(name: &str) -> Person {
        serde_json::from_value(serde_json::json!({ "id": Uuid::from_u128(name.len() as u128), "name": name })).unwrap()
    }

    fn plan(title: &str, whose: &[&Person]) -> Plan {
        Plan {
            occurrence: Occurrence { title: title.into(), ..event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z") },
            title: title.into(),
            place: String::new(),
            color: String::new(),
            icon: None,
            whose: whose.iter().map(|person| person.id).collect(),
            is_mark: false,
            is_private: false,
        }
    }

    fn seen(people: &[Person], plans: &[Plan]) -> Vec<String> {
        let names = |row: &Row| {
            let names: Vec<_> = row.people.iter().map(|person| person.name.as_str()).collect();
            let plans: Vec<_> = row.plans.iter().map(|plan| plan.title.as_str()).collect();
            format!("{}: {}", names.join(", "), plans.join(", "))
        };
        rows(people, plans).iter().map(names).collect()
    }

    #[test]
    fn those_with_the_same_plans_share_a_row() {
        let people = ["Bo", "Ida", "Emma", "Alice"].map(person);
        let [bo, ida, _, alice] = &people;
        assert_eq!(seen(&people, &[]), ["Bo, Ida, Emma, Alice: "]);
        let plans = [plan("Football", &[ida, alice])];
        assert_eq!(seen(&people, &plans), ["Ida, Alice: Football", "Bo, Emma: "], "whoever is free comes last");
        let plans = [plan("Football", &[ida, alice]), plan("Choir", &[alice]), plan("Run", &[bo])];
        assert_eq!(seen(&people, &plans), ["Bo: Run", "Ida: Football", "Alice: Football, Choir", "Emma: "]);
        // What says nothing about whose it is counts for all of them.
        let plans = [plan("Run", &[bo]), plan("Movie night", &[])];
        assert_eq!(seen(&people, &plans), ["Bo: Run, Movie night", "Ida, Emma, Alice: Movie night"]);
    }
}
