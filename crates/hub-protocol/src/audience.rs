use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Who may see something. Every kind of thing uses this, so that sharing is the same everywhere.
///
/// It is written as one word, which also works in an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Audience {
    /// Everyone with an account on this hub.
    #[default]
    Home,
    /// Only whoever asks. Not even the owner of the hub.
    Private,
    /// Only the people in this [`Circle`]. Nobody else can tell that it exists.
    Circle(Uuid),
}

/// Some of the people at home, who share things that the others do not know of. People call it a group if it has a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Circle {
    pub id: Uuid,
    /// `None` if somebody only chose these people for something.
    pub name: Option<String>,
    /// In the order of their ids.
    pub people: Vec<Uuid>,
}

impl Audience {
    /// Whether everyone in it surely sees what is for `other`, asked by somebody who is in both. Two circles may have the
    /// same people in them, but this does not know.
    pub fn is_within(self, other: Self) -> bool {
        self == other || self == Self::Private || other == Self::Home
    }

    /// What it is called for `me`. `home` is everyone with an account here, and `circles` those that `me` is in.
    pub fn label(self, me: Uuid, home: &[(Uuid, String)], circles: &[Circle]) -> String {
        match self {
            Self::Home => EVERYONE.into(),
            Self::Private => PRIVATE.into(),
            Self::Circle(id) => match circles.iter().find(|circle| circle.id == id) {
                Some(circle) => circle.label(me, home),
                None => "Some people at home".into(),
            },
        }
    }
}

const EVERYONE: &str = "Everyone at home";
const PRIVATE: &str = "Private";

impl Circle {
    /// Its name, or who is in it: "You and Kari", or "Everyone except Leo".
    pub fn label(&self, me: Uuid, home: &[(Uuid, String)]) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        let first = |name: &str| name.split_whitespace().next().unwrap_or(name).to_owned();
        let name_of = |id: &Uuid| home.iter().find(|(person, _)| person == id).map(|(_, name)| first(name));
        let mut without = home.iter().filter(|(person, _)| !self.people.contains(person));
        if self.people.len() >= 3
            && let (Some((_, name)), None) = (without.next(), without.next())
        {
            return format!("Everyone except {}", first(name));
        }
        let mut names: Vec<String> = self.people.iter().filter(|id| **id != me).filter_map(name_of).collect();
        names.sort_by_key(|name| name.to_lowercase());
        let is_in = self.people.contains(&me);
        let rest = match names.len() {
            0 if is_in => return "Only you".into(),
            0..=3 => 0,
            many => many - 2,
        };
        names.truncate(names.len() - rest);
        if is_in {
            names.insert(0, "You".into());
        }
        if rest > 0 {
            names.push(format!("{rest} others"));
        }
        match names.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, others)) => format!("{} and {last}", others.join(", ")),
            None => "Some people at home".into(),
        }
    }
}

/// Asks for a circle with these people in it, and whoever asks. With a name it is a new one, whose people can change later.
/// Without one it is always the same for the same people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCircle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub people: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditCircle {
    pub name: String,
    pub people: Vec<Uuid>,
}

impl fmt::Display for Audience {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Home => f.write_str("home"),
            Self::Private => f.write_str("private"),
            Self::Circle(id) => id.fmt(f),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is home, private or the id of a group")]
pub struct NoAudience;

impl FromStr for Audience {
    type Err = NoAudience;

    fn from_str(name: &str) -> Result<Self, NoAudience> {
        match name {
            "home" => Ok(Self::Home),
            "private" => Ok(Self::Private),
            id => id.parse().map(Self::Circle).map_err(|_| NoAudience),
        }
    }
}

impl From<Audience> for String {
    fn from(audience: Audience) -> Self {
        audience.to_string()
    }
}

impl TryFrom<String> for Audience {
    type Error = NoAudience;

    fn try_from(name: String) -> Result<Self, NoAudience> {
        name.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audiences_are_one_word() {
        for audience in [Audience::Home, Audience::Private, Audience::Circle(Uuid::from_u128(7))] {
            assert_eq!(audience.to_string().parse(), Ok(audience));
        }
        assert!("family".parse::<Audience>().is_err());
    }

    #[test]
    fn circles_are_called_after_who_is_in_them() {
        let ids: Vec<Uuid> = (1..=6).map(Uuid::from_u128).collect();
        let names = ["Emil Berg", "Kari Berg", "Leo", "Ida", "Ola", "Åse"];
        let home: Vec<(Uuid, String)> = ids.iter().copied().zip(names.map(String::from)).collect();
        let label = |people: &[usize], home: &[(Uuid, String)]| {
            let people = people.iter().map(|index| ids[*index]).collect();
            Circle { id: Uuid::nil(), name: None, people }.label(ids[0], home)
        };
        assert_eq!(label(&[0, 1], &home), "You and Kari");
        assert_eq!(label(&[0, 1, 2], &home), "You, Kari and Leo");
        assert_eq!(label(&[0, 1, 3, 4, 5], &home), "Everyone except Leo");
        assert_eq!(label(&[0, 1, 2, 3, 4], &home[..5]), "You, Ida, Kari and 2 others");
        assert_eq!(label(&[0, 1], &home[..3]), "You and Kari", "it says who is in it as long as that is short");
        assert_eq!(label(&[0], &home), "Only you", "the others are gone");
        let named = Circle { id: Uuid::nil(), name: Some("Parents".into()), people: vec![ids[0], ids[1]] };
        assert_eq!(Audience::Circle(named.id).label(ids[0], &home, &[named]), "Parents");
    }
}
