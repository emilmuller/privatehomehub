//! Who may see something, in the same words everywhere.

use hub_protocol::{Audience, Circle, homes::OtherHome};
use hub_words::listed;
use uuid::Uuid;

const HIDDEN: &str = "Hidden from everyone else.";
/// For a group that they are not in themselves, so its name stays out of it.
const CAN_GROW: &str = "Someone else can add more people.";

/// Everybody that an app knows by name.
#[derive(Debug, Clone, Copy)]
pub struct Everyone<'a> {
    /// Whoever is signed in.
    pub me: Uuid,
    /// The people at home who have an account.
    pub people: &'a [(Uuid, String)],
    /// Those that `me` is in.
    pub circles: &'a [Circle],
    pub homes: &'a [OtherHome],
}

impl<'a> Everyone<'a> {
    /// Every audience that this person can put something into right now, the home first.
    pub fn audiences(&self) -> Vec<Audience> {
        let circles = self.circles.iter().map(|circle| Audience::Circle(circle.id));
        [Audience::Home, Audience::Private].into_iter().chain(circles).collect()
    }

    /// The group that this is for, unless its people were only chosen for one thing.
    pub fn group(&self, audience: Audience) -> Option<&'a Circle> {
        let Audience::Circle(id) = audience else { return None };
        self.circles.iter().find(|circle| circle.id == id && circle.name.is_some())
    }

    /// The groups that this is for: several, with or without other people, or only one.
    pub fn groups(&self, audience: Audience) -> Vec<&'a Circle> {
        let Audience::Circle(id) = audience else { return Vec::new() };
        let Some(circle) = self.circles.iter().find(|circle| circle.id == id) else { return Vec::new() };
        match circle.name {
            Some(_) => vec![circle],
            None => self.circles.iter().filter(|group| circle.groups.contains(&group.id)).collect(),
        }
    }

    /// Whether everyone who can see what is for `one` can also see what is for `other`.
    pub fn is_within(&self, one: Audience, other: Audience) -> bool {
        one.is_within_as_known(other, self.circles)
    }

    /// Everyone, only this person, the groups, or who is in the circle: “Everyone at home”, “Private”, “Football and Leo”,
    /// “You and Kari”.
    pub fn seen_by(&self, audience: Audience) -> String {
        audience.label(self.me, self.people, self.circles)
    }

    /// Who is in it, without the name of a group.
    pub fn members(&self, circle: &Circle) -> String {
        circle.members(self.me, self.people)
    }

    /// Who is in it, if it is called after a group: “You and Kari”. For anything else, [`seen_by`](Self::seen_by) says it
    /// already.
    pub fn seen_by_members(&self, audience: Audience) -> Option<String> {
        let Audience::Circle(id) = audience else { return None };
        let circle = self.circles.iter().find(|circle| circle.id == id)?;
        (!self.groups(audience).is_empty()).then(|| self.members(circle))
    }

    /// The same as [`seen_by`](Self::seen_by), also for whoever doesn't know the group: “Parents (you and Kari)”.
    pub fn seen_by_whom(&self, audience: Audience) -> String {
        let name = self.seen_by(audience);
        match self.seen_by_members(audience) {
            Some(people) => format!("{name} ({})", inside(&people)),
            None => name,
        }
    }

    /// Each of them by name, for whoever wants to know it exactly.
    pub fn one_by_one(&self, audience: Audience) -> String {
        match audience {
            Audience::Home => listed(self.people.iter().map(|(_, name)| name)),
            Audience::Private => "Only you. Administrators can't see it either.".into(),
            Audience::Circle(_) => self.seen_by_members(audience).unwrap_or_default(),
        }
    }

    /// The whole sentence about what is in one place: “Only you and Kari can see files here.”
    pub fn who_can_see(&self, audience: Audience, what: &str) -> String {
        self.who_can("see", audience, what)
    }

    /// The same for what those who see it can change as well: “Everyone at home can see and change files here.”
    pub fn who_can_see_and_change(&self, audience: Audience, what: &str) -> String {
        self.who_can("see and change", audience, what)
    }

    fn who_can(&self, deed: &str, audience: Audience, what: &str) -> String {
        let people = self.seen_by_members(audience).unwrap_or_else(|| self.seen_by(audience));
        let words = match audience {
            Audience::Home => format!("Everyone at home can {deed} {what}."),
            Audience::Private => format!("Only you can {deed} {what}. Not even administrators can."),
            Audience::Circle(_) if says_who_does_not(&people) => format!("{people} can {deed} {what}."),
            Audience::Circle(_) => format!("Only {} can {deed} {what}.", inside(&people)),
        };
        self.and_growth(audience, words)
    }

    /// Whether somebody else can let more people see it is worth knowing before they put something there.
    fn and_growth(&self, audience: Audience, words: String) -> String {
        let is_it = |circle: &Circle| Audience::Circle(circle.id) == audience;
        match self.circles.iter().any(|circle| is_it(circle) && circle.can_grow) {
            true => format!("{words} {CAN_GROW}"),
            false => words,
        }
    }

    /// What a page is called that has `things` for them: “Files for Parents”, “Files for you and Kari”.
    pub fn things_for(&self, audience: Audience, things: &str) -> String {
        let name = self.seen_by(audience);
        match audience {
            Audience::Private => format!("Private {}", things.to_lowercase()),
            _ if !self.groups(audience).is_empty() => format!("{things} for {name}"),
            _ => format!("{things} for {}", inside(&name)),
        }
    }

    /// What it means, for a line under the choice: who is in a group with a name, and who doesn't see it.
    pub fn means(&self, audience: Audience) -> String {
        let words = match audience {
            Audience::Home => "Includes people who get an account later.".into(),
            Audience::Private => "Hidden from everyone but you.".into(),
            Audience::Circle(_) => match self.seen_by_members(audience) {
                Some(people) if says_who_does_not(&people) => format!("{people}."),
                Some(people) => format!("{people}. {HIDDEN}"),
                None => HIDDEN.into(),
            },
        };
        self.and_growth(audience, words)
    }

    /// The same for something that these other homes can see as well.
    pub fn means_with(&self, audience: Audience, homes: &[Uuid]) -> String {
        let names = match homes.len() {
            0 => return self.means(audience),
            1..=2 => listed(homes.iter().map(|home| self.home(*home))),
            many => format!("{many} other homes"),
        };
        match audience {
            Audience::Home => format!("Includes people who get an account later. {names} can also see it."),
            Audience::Private => format!("Hidden from everyone else at home. {names} can also see it."),
            Audience::Circle(_) => match self.seen_by_members(audience) {
                Some(people) => format!("{people}. {names} can also see it."),
                None => format!("{names} can also see it."),
            },
        }
    }

    pub fn home(&self, id: Uuid) -> &'a str {
        self.homes.iter().find(|home| home.id == id).map_or("Another home", |home| &home.name)
    }

    /// Which other homes, in as little room as there is for it.
    pub fn homes_in_short(&self, homes: &[Uuid]) -> Option<String> {
        match homes {
            [] => None,
            [home] => Some(self.home(*home).into()),
            many => Some(format!("{} homes", many.len())),
        }
    }
}

/// The picture that stands for it.
pub fn icon(audience: Audience) -> &'static str {
    match audience {
        Audience::Home => "people",
        Audience::Private => "lock",
        Audience::Circle(_) => "group",
    }
}

/// Whether the words say already that nobody else sees it: “Everyone at home except Leo”, “Only you”.
fn says_who_does_not(people: &str) -> bool {
    ["Everyone", "Only"].iter().any(|word| people.starts_with(word))
}

/// The way it is written in the middle of a sentence: “Only you and Kari can see files here.”
fn inside(people: &str) -> String {
    // Anything else is the name of somebody.
    match people.split([' ', ',']).next() {
        Some("You" | "Everyone" | "Only" | "Some") => people[..1].to_lowercase() + &people[1..],
        _ => people.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_says_who_is_in_it() {
        let id = Uuid::from_u128;
        let people = [(id(1), "Bob".to_owned()), (id(2), "Kari Berg".to_owned()), (id(3), "Leo".to_owned())];
        let named = |number, name: Option<&str>, people: &[u128]| Circle {
            id: id(number),
            name: name.map(Into::into),
            ..Circle::of(people.iter().map(|one| id(*one)).collect())
        };
        let both = Circle { groups: vec![id(8)], besides: vec![id(3)], ..named(10, None, &[1, 2, 3]) };
        let circles = [named(8, Some("Parents"), &[1, 2]), named(9, None, &[1, 2]), both];
        let all = Everyone { me: id(1), people: &people, circles: &circles, homes: &[] };
        let [parents, chosen, both] = [8, 9, 10].map(|one| Audience::Circle(id(one)));
        assert_eq!(all.audiences(), [Audience::Home, Audience::Private, parents, chosen, both]);
        assert_eq!(
            (all.seen_by(parents), all.seen_by_whom(parents)),
            ("Parents".into(), "Parents (you and Kari)".into())
        );
        assert_eq!((all.seen_by(chosen), all.seen_by_members(chosen)), ("You and Kari".into(), None));
        assert_eq!(all.who_can_see(chosen, "files here"), "Only you and Kari can see files here.");
        assert_eq!(all.who_can_see_and_change(Audience::Home, "these"), "Everyone at home can see and change these.");
        assert_eq!(
            all.who_can_see_and_change(Audience::Private, "these"),
            "Only you can see and change these. Not even administrators can."
        );
        assert_eq!(all.things_for(parents, "Files"), "Files for Parents");
        assert_eq!(all.things_for(chosen, "Files"), "Files for you and Kari");
        assert_eq!(all.means(parents), "You and Kari. Hidden from everyone else.");
        assert_eq!(
            all.means_with(Audience::Private, &[id(7)]),
            "Hidden from everyone else at home. Another home can also see it."
        );
        assert_eq!(all.seen_by_whom(both), "Parents and Leo (you, Kari and Leo)");
        assert_eq!(all.who_can_see(both, "files here"), "Only you, Kari and Leo can see files here.");
        assert_eq!(all.things_for(both, "Files"), "Files for Parents and Leo");
        let as_leo = Circle { can_grow: true, ..named(10, None, &[1, 2, 3]) };
        let as_leo = Everyone { me: id(3), circles: &[as_leo], ..all };
        assert_eq!(as_leo.means(both), "Hidden from everyone else. Someone else can add more people.");
        assert!(all.is_within(parents, both) && !all.is_within(both, parents) && all.group(both).is_none());
        assert_eq!(all.one_by_one(Audience::Home), "Bob, Kari Berg and Leo");
    }
}
