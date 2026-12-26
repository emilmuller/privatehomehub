//! Who may know what a conversation has seen.
//!
//! Most of what the hub knows is there for everyone at home. The rest belongs to one person, or to a group of people at
//! home. The AI of a person sees all of that, so the hub keeps in mind whose things are in each conversation. Before any
//! of it can get to someone who may not know it, somebody who may has to say yes. The model has no say in this, so nothing
//! it reads can talk it out of it.

use std::collections::BTreeSet;

use hub_protocol::Audience;
use uuid::Uuid;

use crate::groups::Groups;

/// The most secret thing that something contains.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Secrecy {
    /// Everyone at home may know all of it.
    #[default]
    Open,
    /// Something is from these groups, and nothing is from the person alone.
    Groups(BTreeSet<Uuid>),
    /// Something is only for whoever the AI works for: a person, or the people in a chat.
    Own,
}

impl Secrecy {
    pub fn is_open(&self) -> bool {
        *self == Self::Open
    }

    /// Of both together.
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Own, _) | (_, Self::Own) => Self::Own,
            (Self::Open, other) | (other, Self::Open) => other,
            (Self::Groups(some), Self::Groups(others)) => Self::Groups(some.into_iter().chain(others).collect()),
        }
    }

    /// Whether something that these people see makes it no more secret than it is.
    pub fn includes(&self, audience: Audience) -> bool {
        self.clone().and(audience.into()) == *self
    }

    /// The groups, if there is nothing but what these know.
    pub fn groups(&self) -> Vec<Uuid> {
        match self {
            Self::Groups(groups) => groups.iter().copied().collect(),
            Self::Open | Self::Own => Vec::new(),
        }
    }

    /// As it is in the books, where something private belongs to the person as long as nothing else is said.
    pub fn read(private: bool, groups: Vec<Uuid>) -> Self {
        match (private, groups.is_empty()) {
            (false, _) => Self::Open,
            (true, true) => Self::Own,
            (true, false) => Self::Groups(groups.into_iter().collect()),
        }
    }

    /// Whether these people may know all of it. `None` stands for everyone at home.
    pub fn is_known_to(&self, people: Option<&[Uuid]>, groups: &Groups) -> bool {
        match self {
            Self::Open => true,
            Self::Own => false,
            // A group that is gone, or that the person has left, cannot be asked who was in it.
            Self::Groups(from) => people.is_some_and(|people| {
                from.iter().all(|id| {
                    groups.get(*id).is_some_and(|group| people.iter().all(|person| group.people.contains(person)))
                })
            }),
        }
    }
}

impl From<Audience> for Secrecy {
    fn from(audience: Audience) -> Self {
        match audience {
            Audience::Home => Self::Open,
            Audience::Private => Self::Own,
            Audience::Circle(id) => Self::Groups([id].into()),
        }
    }
}

/// `true` for something private, without knowing more about it.
impl From<bool> for Secrecy {
    fn from(private: bool) -> Self {
        if private { Self::Own } else { Self::Open }
    }
}

impl FromIterator<Audience> for Secrecy {
    fn from_iter<I: IntoIterator<Item = Audience>>(all: I) -> Self {
        all.into_iter().map(Self::from).fold(Self::Open, Self::and)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strictest_part_counts() {
        let [a, b] = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let of = |all: &[Audience]| all.iter().copied().collect::<Secrecy>();
        assert!(of(&[Audience::Home, Audience::Home]).is_open() && of(&[]).is_open());
        assert_eq!(of(&[Audience::Home, Audience::Circle(a)]), Secrecy::Groups([a].into()));
        assert_eq!(of(&[Audience::Circle(b), Audience::Circle(a)]).groups(), [a, b]);
        assert_eq!(of(&[Audience::Circle(b), Audience::Private, Audience::Circle(a)]), Secrecy::Own);
        let of_a = of(&[Audience::Circle(a)]);
        assert!(of_a.includes(Audience::Home) && of_a.includes(Audience::Circle(a)));
        assert!(!of_a.includes(Audience::Circle(b)) && !of_a.includes(Audience::Private));
        for one in [Secrecy::Open, Secrecy::Own, Secrecy::Groups([a, b].into())] {
            assert_eq!(Secrecy::read(!one.is_open(), one.groups()), one);
        }
    }
}
