//! Who may see something, in the same words everywhere.

use hub_protocol::{Audience, Circle, homes::OtherHome};
use hub_words::listed;
use uuid::Uuid;

const HIDDEN: &str = "Hidden from everyone else.";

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

    /// Everyone, only this person, or who is in the circle: “Everyone at home”, “Private”, “You and Kari”.
    pub fn seen_by(&self, audience: Audience) -> String {
        audience.label(self.me, self.people, self.circles)
    }

    /// Who is in it, without the name of a group.
    pub fn members(&self, circle: &Circle) -> String {
        Circle { name: None, ..circle.clone() }.label(self.me, self.people)
    }

    /// Who is in a group that has a name: “You and Kari”. For anything else, [`seen_by`](Self::seen_by) says it already.
    pub fn seen_by_members(&self, audience: Audience) -> Option<String> {
        Some(self.members(self.group(audience)?))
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
        let people = self.seen_by_members(audience).unwrap_or_else(|| self.seen_by(audience));
        match audience {
            Audience::Home => format!("Everyone at home can see {what}."),
            Audience::Private => format!("Only you can see {what}. Not even administrators can."),
            Audience::Circle(_) if says_who_does_not(&people) => format!("{people} can see {what}."),
            Audience::Circle(_) => format!("Only {} can see {what}.", inside(&people)),
        }
    }

    /// What a page is called that has `things` for them: “Files for Parents”, “Files for you and Kari”.
    pub fn things_for(&self, audience: Audience, things: &str) -> String {
        let name = self.seen_by(audience);
        match audience {
            Audience::Private => format!("Private {}", things.to_lowercase()),
            _ if self.group(audience).is_some() => format!("{things} for {name}"),
            _ => format!("{things} for {}", inside(&name)),
        }
    }

    /// What it means, for a line under the choice: who is in a group with a name, and who doesn't see it.
    pub fn means(&self, audience: Audience) -> String {
        match audience {
            Audience::Home => "Includes people who get an account later.".into(),
            Audience::Private => "Hidden from everyone but you.".into(),
            Audience::Circle(_) => match self.seen_by_members(audience) {
                Some(people) if says_who_does_not(&people) => format!("{people}."),
                Some(people) => format!("{people}. {HIDDEN}"),
                None => HIDDEN.into(),
            },
        }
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

    /// This person and `others`, who share nothing yet that only they can see.
    pub fn you_and(&self, others: &[Uuid]) -> String {
        let names = others.iter().filter_map(|id| self.people.iter().find(|(person, _)| person == id));
        listed(std::iter::once("You").chain(names.map(|(_, name)| name.as_str())))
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

/// Whether the words say already that nobody else sees it: “Everyone except Leo”, “Only you”.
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
        let circles = [named(8, Some("Parents"), &[1, 2]), named(9, None, &[1, 2])];
        let all = Everyone { me: id(1), people: &people, circles: &circles, homes: &[] };
        let [parents, chosen] = [8, 9].map(|one| Audience::Circle(id(one)));
        assert_eq!(all.audiences(), [Audience::Home, Audience::Private, parents, chosen]);
        assert_eq!(
            (all.seen_by(parents), all.seen_by_whom(parents)),
            ("Parents".into(), "Parents (you and Kari)".into())
        );
        assert_eq!((all.seen_by(chosen), all.seen_by_members(chosen)), ("You and Kari".into(), None));
        assert_eq!(all.who_can_see(chosen, "files here"), "Only you and Kari can see files here.");
        assert_eq!(all.things_for(parents, "Files"), "Files for Parents");
        assert_eq!(all.things_for(chosen, "Files"), "Files for you and Kari");
        assert_eq!(all.means(parents), "You and Kari. Hidden from everyone else.");
        assert_eq!(
            all.means_with(Audience::Private, &[id(7)]),
            "Hidden from everyone else at home. Another home can also see it."
        );
        assert_eq!(all.one_by_one(Audience::Home), "Bob, Kari Berg and Leo");
        assert_eq!(all.you_and(&[id(3)]), "You and Leo");
    }
}
