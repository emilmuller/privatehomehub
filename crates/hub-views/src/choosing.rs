//! Choosing several groups and people who can see something together, and what comes of it.

use std::collections::BTreeSet;

use hub_protocol::{Audience, Chosen, Circle};
use hub_words::listed;
use uuid::Uuid;

use crate::{audience::Everyone, chat::first_name};

impl<'a> Everyone<'a> {
    /// What was selected for something that is there already. Nobody was for what everyone sees, or only one person.
    pub fn chosen_for(&self, audience: Audience) -> Chosen {
        let Audience::Circle(id) = audience else { return Chosen::default() };
        let Some(circle) = self.circles.iter().find(|circle| circle.id == id) else { return Chosen::default() };
        let (groups, people) = match (&circle.name, circle.groups.as_slice()) {
            (Some(_), _) => ([id].into(), &[][..]),
            (None, []) => (BTreeSet::new(), circle.people.as_slice()),
            (None, groups) => (groups.iter().copied().collect(), circle.besides.as_slice()),
        };
        Chosen { groups, people: people.iter().copied().filter(|person| *person != self.me).collect() }
    }

    /// What it is called: “Football and Leo”, or “You and Kari”.
    pub fn name_of_chosen(&self, chosen: &Chosen) -> String {
        chosen.circle(self.me, self.circles).label(self.me, self.people, self.circles)
    }

    fn groups_of(&self, chosen: &Chosen) -> Vec<&'a Circle> {
        self.circles.iter().filter(|circle| circle.name.is_some() && chosen.groups.contains(&circle.id)).collect()
    }

    /// The names of the selected groups that somebody is in: “Football and Parents”.
    pub fn comes_with(&self, person: Uuid, chosen: &Chosen) -> Option<String> {
        let groups = self.groups_of(chosen).into_iter().filter(|group| group.people.contains(&person));
        let names: Vec<_> = groups.filter_map(|group| group.name.as_deref()).collect();
        (!names.is_empty()).then(|| listed(names))
    }

    /// Who sees it by name, and who doesn't: “Visible to: You, Kari and Leo. Hidden from Rose.”
    pub fn visible_to(&self, chosen: &Chosen) -> String {
        let seen = chosen.circle(self.me, self.circles).people;
        let others = self.people.iter().filter(|(id, _)| *id != self.me);
        let (visible, hidden): (Vec<_>, Vec<_>) = others.partition(|(id, _)| seen.contains(id));
        let [visible, hidden] = [visible, hidden].map(|people| people.into_iter().map(|(_, name)| first_name(name)));
        let visible = format!("Visible to: {}.", listed(std::iter::once("You").chain(visible)));
        match hidden.collect::<Vec<_>>() {
            hidden if hidden.is_empty() => visible,
            hidden if hidden.len() > 3 => format!("{visible} Hidden from everyone else."),
            hidden => format!("{visible} Hidden from {}.", listed(hidden)),
        }
    }

    /// Who else comes to see it later.
    pub fn visible_later(&self, chosen: &Chosen) -> Option<String> {
        let seen = chosen.circle(self.me, self.circles).people;
        if self.people.iter().all(|(id, _)| seen.contains(id)) {
            return Some("This is everyone at home right now, but not people who get an account later.".into());
        }
        let names: Vec<_> = self.groups_of(chosen).into_iter().filter_map(|group| group.name.as_deref()).collect();
        match names.len() {
            0 => None,
            1 | 2 => Some(format!("People who join {} later can see it too.", names.join(" or "))),
            _ => Some("People who join one of these groups later can see it too.".into()),
        }
    }

    /// Those who see what is for `now`, but not what is for these: “Alice and Emma”.
    pub fn left_out(&self, now: Audience, chosen: &Chosen) -> Option<String> {
        let still = chosen.circle(self.me, self.circles).people;
        let sees = |person: &Uuid| match now {
            Audience::Home => true,
            Audience::Private => false,
            Audience::Circle(id) => self.circles.iter().any(|one| one.id == id && one.people.contains(person)),
        };
        let out = self.people.iter().filter(|(id, _)| sees(id) && !still.contains(id));
        let names: Vec<_> = out.map(|(_, name)| first_name(name)).collect();
        (!names.is_empty()).then(|| listed(names))
    }

    /// Those whom one of the groups leaves out on purpose, but who see it for another reason: “Rose isn't in “Rose's
    /// birthday”, but can see this as a member of Family.”
    ///
    /// Nobody says why a group is without somebody. It is likely on purpose if it has everyone else in it, or if it is
    /// called after them.
    pub fn visible_anyway(&self, chosen: &Chosen) -> Option<String> {
        let seen = chosen.circle(self.me, self.circles).people;
        self.groups_of(chosen).into_iter().find_map(|group| {
            let name = group.name.as_deref()?;
            let without: Vec<_> = self.people.iter().filter(|(id, _)| !group.people.contains(id)).collect();
            let is_only_one = without.len() == 1 && self.people.len() > 2;
            let is_meant = |full: &str| is_only_one || is_called_after(name, first_name(full));
            let (id, full) = without.into_iter().find(|(id, full)| seen.contains(id) && is_meant(full))?;
            let who = first_name(full);
            Some(match self.comes_with(*id, chosen) {
                Some(others) => format!("{who} isn't in “{name}”, but can see this as a member of {others}."),
                None => format!("{who} isn't in “{name}”, but can see this because you selected {who}."),
            })
        })
    }
}

/// Whether the name of a group has the name of somebody in it: “Rose's birthday”, “Gift for Rose”, “Jonas' tur”.
fn is_called_after(group: &str, first: &str) -> bool {
    let first = first.to_lowercase();
    let group = group.to_lowercase();
    let mut words = group.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty());
    // Some languages write it without an apostrophe.
    words.any(|word| word == first || word.strip_suffix('s') == Some(&first))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: fn(u128) -> Uuid = Uuid::from_u128;

    fn group(number: u128, name: Option<&str>, people: &[u128]) -> Circle {
        Circle { id: ID(number), name: name.map(Into::into), ..Circle::of(people.iter().copied().map(ID).collect()) }
    }

    fn chosen(groups: &[u128], people: &[u128]) -> Chosen {
        let [groups, people] = [groups, people].map(|ids| ids.iter().copied().map(ID).collect());
        Chosen { groups, people }
    }

    #[test]
    fn it_says_who_sees_it_in_the_end() {
        let people = ["Bob Berg", "Kari Berg", "Leo", "Rose"].map(String::from);
        let people: Vec<(Uuid, String)> = (1..).map(ID).zip(people).collect();
        let both = Circle { groups: vec![ID(11)], besides: vec![ID(3)], ..group(14, None, &[1, 2, 3]) };
        let circles = [
            group(11, Some("Parents"), &[1, 2]),
            group(12, Some("Rose's birthday"), &[1, 2, 3]),
            group(13, Some("Girls"), &[1, 2, 4]),
            both,
            group(15, None, &[1, 4]),
        ];
        let all = Everyone { me: ID(1), people: &people, circles: &circles, homes: &[] };

        let start = |number| all.chosen_for(Audience::Circle(ID(number)));
        assert_eq!(start(11), chosen(&[11], &[]));
        assert_eq!(start(14), chosen(&[11], &[3]));
        assert_eq!(start(15), chosen(&[], &[4]), "everybody knows that they see it themselves");
        assert!(all.chosen_for(Audience::Home).is_empty());

        let parents_and_leo = chosen(&[11], &[2, 3]);
        assert_eq!(
            (all.name_of_chosen(&parents_and_leo), all.name_of_chosen(&start(15))),
            ("Parents and Leo".into(), "You and Rose".into())
        );
        assert_eq!(all.visible_to(&parents_and_leo), "Visible to: You, Kari and Leo. Hidden from Rose.");
        let parents_and_leo_now = Audience::Circle(ID(14));
        assert_eq!(all.left_out(parents_and_leo_now, &chosen(&[12], &[])), None, "all three are in this one as well");
        assert_eq!(all.left_out(parents_and_leo_now, &chosen(&[], &[4])).unwrap(), "Kari and Leo");
        assert_eq!(all.left_out(Audience::Private, &chosen(&[], &[4])), None);
        assert_eq!(all.visible_later(&parents_and_leo).unwrap(), "People who join Parents later can see it too.");
        assert_eq!(all.comes_with(ID(2), &parents_and_leo).unwrap(), "Parents");
        assert_eq!((all.comes_with(ID(3), &parents_and_leo), all.visible_anyway(&parents_and_leo)), (None, None));

        let words = |groups, people| all.visible_anyway(&chosen(groups, people));
        assert_eq!(
            words(&[12, 13], &[]).unwrap(),
            "Rose isn't in “Rose's birthday”, but can see this as a member of Girls."
        );
        assert_eq!(
            words(&[12], &[4]).unwrap(),
            "Rose isn't in “Rose's birthday”, but can see this because you selected Rose."
        );
        assert_eq!(words(&[11, 12], &[]), None);
        assert!(all.visible_later(&chosen(&[12, 13], &[])).unwrap().starts_with("This is everyone at home right now"));
        assert_eq!(all.visible_later(&chosen(&[], &[3])), None);
    }

    #[test]
    fn a_group_can_be_called_after_somebody() {
        for name in ["Rose's birthday", "Gift for Rose", "Roses bursdag", "ROSE"] {
            assert!(is_called_after(name, "Rose"), "{name}");
        }
        assert!(!is_called_after("Rosemary and thyme", "Rose"));
    }
}
