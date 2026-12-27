use std::{collections::BTreeSet, fmt, str::FromStr};

use hub_words::listed;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{HubKey, chats::NewChat};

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

impl Audience {
    /// Whatever somebody adds is theirs alone until they let others see it. Only what they add inside of something that
    /// others have, such as an event in a calendar, is for the same people from the start. Every form begins with this.
    /// A post is the exception, because there is no other reason to write one.
    pub const OF_NEW: Self = Self::Private;
}

/// Some of the people at home, who share things that the others do not know of. People call it a group if it has a name.
///
/// A group is the same everywhere: it has its own files, photos, calendars, notes and contacts, and one chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Circle {
    pub id: Uuid,
    /// `None` if somebody only chose these people for something.
    pub name: Option<String>,
    /// Everyone who is in it at this moment, in the order of their ids.
    pub people: Vec<Uuid>,
    /// The groups that this is for, if somebody chose several groups and people at once. It has no name then. Whoever comes
    /// into one of them is in here as well from then on. These are only those that whoever asks is in themselves: they do
    /// not hear of any others, and see who is in those among the people.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Uuid>,
    /// Those who are in here also without these groups, as far as whoever asks can tell. Empty without groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub besides: Vec<Uuid>,
    /// Whether more people can come in through a group that whoever asks is not in. They hear that much, because it is their
    /// things that others would see, but not which group that is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_grow: bool,
    /// Those who are in it again once they can sign in to the account that they had, or once somebody else in here has said
    /// that a new one is theirs. Until then, they see nothing of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<Uuid>,
    /// When somebody last gave it another name or other people. Its chat follows whatever is newest.
    #[serde(default)]
    pub changed: Timestamp,
    /// Who did that. Their apps are the first to tell the chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<Uuid>,
    /// Whose apps start its chat by themselves, because the group was made without one of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_by: Option<Uuid>,
}

impl Audience {
    /// Whether everyone in it surely sees what is for `other`, asked by somebody who is in both. Two circles may have the
    /// same people in them, but this does not know.
    pub fn is_within(self, other: Self) -> bool {
        self == other || self == Self::Private || other == Self::Home
    }

    /// Who can see something that says something about two things, such as that a contact comes to an event. Of two circles,
    /// nobody outside of the first.
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Home, other) => other,
            (_, Self::Private) => Self::Private,
            (one, _) => one,
        }
    }

    /// The same for whoever knows the circles that they are in. Everyone at home is more than all who are here now.
    pub fn is_within_as_known(self, other: Self, circles: &[Circle]) -> bool {
        let find = |id| circles.iter().find(|circle| circle.id == id);
        self.is_within(other)
            || match (self, other) {
                (Self::Circle(one), Self::Circle(other)) => find(one).zip(find(other)).is_some_and(|(one, other)| {
                    one.people.iter().chain(&one.waiting).all(|person| other.people.contains(person))
                }),
                _ => false,
            }
    }

    /// What it is called for `me`. `home` is everyone with an account here, and `circles` those that `me` is in.
    pub fn label(self, me: Uuid, home: &[(Uuid, String)], circles: &[Circle]) -> String {
        match self {
            Self::Home => EVERYONE.into(),
            Self::Private => PRIVATE.into(),
            Self::Circle(id) => match circles.iter().find(|circle| circle.id == id) {
                Some(circle) => circle.label(me, home, circles),
                None => "Some people at home".into(),
            },
        }
    }
}

const EVERYONE: &str = "Everyone at home";
const PRIVATE: &str = "Private";

impl Circle {
    /// These people, without anything that they share.
    pub fn of(people: Vec<Uuid>) -> Self {
        Self {
            id: Uuid::nil(),
            name: None,
            people,
            groups: Vec::new(),
            besides: Vec::new(),
            can_grow: false,
            waiting: Vec::new(),
            changed: Timestamp::default(),
            changed_by: None,
            chat_by: None,
        }
    }

    /// What the id of its chat is made of, see [`NewChat::seed`]. So there is never a second one, whoever starts it.
    pub fn chat_seed(id: Uuid) -> Vec<u8> {
        [b"group ".as_slice(), id.as_bytes()].concat()
    }

    /// The id of its chat, which may not have begun yet. The hub of this home keeps it.
    pub fn chat(id: Uuid, home: HubKey) -> Uuid {
        NewChat::id_of(home, &Self::chat_seed(id))
    }

    /// Its name, what it is made of, or who is in it: "Parents", "Football and Emma", "You and Kari", or "Everyone at
    /// home except Leo". `circles` are those that `me` is in.
    pub fn label(&self, me: Uuid, home: &[(Uuid, String)], circles: &[Self]) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        let names = |id: &Uuid| circles.iter().find(|circle| circle.id == *id)?.name.clone();
        match self.groups.iter().map(names).collect::<Option<Vec<_>>>() {
            Some(groups) if !groups.is_empty() => self.parts(groups, me, home),
            _ => self.members(me, home),
        }
    }

    /// Everyone who is in it, whatever it is called.
    pub fn members(&self, me: Uuid, home: &[(Uuid, String)]) -> String {
        let mut without = home.iter().filter(|(person, _)| !self.people.contains(person));
        if self.people.len() >= 3
            && let (Some((_, name)), None) = (without.next(), without.next())
        {
            return format!("Everyone at home except {}", first_name(name));
        }
        let mut names = in_short(self.people.iter().filter(|id| **id != me), home);
        let is_in = self.people.contains(&me);
        if is_in && names.is_empty() {
            return "Only you".into();
        }
        if is_in {
            names.insert(0, "You".into());
        }
        if names.is_empty() { "Some people at home".into() } else { listed(&names) }
    }

    /// The groups, and after them the people who see it also without these.
    fn parts(&self, mut names: Vec<String>, me: Uuid, home: &[(Uuid, String)]) -> String {
        names.sort_by_key(|name| name.to_lowercase());
        let besides = in_short(self.besides.iter().filter(|id| **id != me), home);
        // Otherwise it would be called the same as the group.
        if names.len() == 1 && besides.is_empty() && self.besides.contains(&me) {
            names.push("you".into());
        }
        names.extend(besides);
        listed(&names)
    }
}

fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// The first names of these people, or of a few if there are many.
fn in_short<'a>(people: impl Iterator<Item = &'a Uuid>, home: &[(Uuid, String)]) -> Vec<String> {
    let name_of = |id: &Uuid| home.iter().find(|(person, _)| person == id).map(|(_, name)| first_name(name).to_owned());
    let mut names: Vec<String> = people.filter_map(name_of).collect();
    names.sort_by_key(|name| name.to_lowercase());
    if names.len() > 3 {
        let rest = names.len() - 2;
        names.truncate(2);
        names.push(format!("{rest} others"));
    }
    names
}

/// Any groups and people that somebody selects for something. They see it themselves in any case, and are not among them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    /// Whoever comes into one of these later sees it, too.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub groups: BTreeSet<Uuid>,
    /// Those who were selected one by one. Some can be in one of the groups as well.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub people: BTreeSet<Uuid>,
}

impl Chosen {
    /// Only people, and no group.
    pub fn people(people: impl IntoIterator<Item = Uuid>) -> Self {
        Self { groups: BTreeSet::new(), people: people.into_iter().collect() }
    }

    /// Nobody besides whoever selects.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.people.is_empty()
    }

    /// The circle that is made for them, as `me` sees it, who selects them. `circles` are those that `me` is in.
    pub fn circle(&self, me: Uuid, circles: &[Circle]) -> Circle {
        let of_groups: Vec<&Circle> = circles.iter().filter(|circle| self.groups.contains(&circle.id)).collect();
        let in_groups: BTreeSet<Uuid> = of_groups.iter().flat_map(|group| group.people.iter().copied()).collect();
        let besides: Vec<Uuid> = self.people.iter().copied().filter(|person| !in_groups.contains(person)).collect();
        let people: BTreeSet<Uuid> = besides.iter().copied().chain(in_groups).chain([me]).collect();
        let groups: Vec<Uuid> = of_groups.into_iter().map(|group| group.id).collect();
        let besides = if groups.is_empty() { Vec::new() } else { besides };
        Circle { groups, besides, ..Circle::of(people.into_iter().collect()) }
    }
}

/// Asks for a circle with these people in it, and whoever asks. With a name it is a new one, whose people can change later.
/// Without one it is always the same for the same people and groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCircle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub people: Vec<Uuid>,
    /// Groups that whoever asks is in, whose people are in it as well for as long as they are in the group. Only for
    /// something without a name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Uuid>,
    /// Whether whoever asks starts the chat of the group, too. Then people of other homes can be in it as well, whom only
    /// the chat knows, so nobody else from home has to be.
    #[serde(default)]
    pub starts_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditCircle {
    pub name: String,
    pub people: Vec<Uuid>,
}

/// A group that somebody has deleted. Nobody sees anything of it, but everybody who was in it can still bring it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedCircle {
    pub circle: Circle,
    pub deleted: Timestamp,
    pub by: Uuid,
}

/// How long a deleted group can be brought back. After that, everything in it is gone for good.
pub const KEEP_DELETED_CIRCLES: jiff::SignedDuration = jiff::SignedDuration::from_hours(30 * 24);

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
    fn only_those_who_see_both() {
        let (one, other) = (Audience::Circle(Uuid::from_u128(1)), Audience::Circle(Uuid::from_u128(2)));
        for (event, file, seen_by) in [
            (Audience::Home, Audience::Home, Audience::Home),
            (Audience::Home, Audience::Private, Audience::Private),
            (Audience::Private, Audience::Home, Audience::Private),
            (Audience::Home, one, one),
            (one, Audience::Home, one),
            (one, Audience::Private, Audience::Private),
            (Audience::Private, one, Audience::Private),
            (one, other, one),
        ] {
            assert_eq!(event.and(file), seen_by, "{event:?} and {file:?}");
        }
    }

    #[test]
    fn circles_are_called_after_who_is_in_them() {
        let ids: Vec<Uuid> = (1..=6).map(Uuid::from_u128).collect();
        let names = ["Emil Berg", "Kari Berg", "Leo", "Ida", "Ola", "Åse"];
        let home: Vec<(Uuid, String)> = ids.iter().copied().zip(names.map(String::from)).collect();
        let label = |people: &[usize], home: &[(Uuid, String)]| {
            let people = people.iter().map(|index| ids[*index]).collect();
            Circle::of(people).label(ids[0], home, &[])
        };
        assert_eq!(label(&[0, 1], &home), "You and Kari");
        assert_eq!(label(&[0, 1, 2], &home), "You, Kari and Leo");
        assert_eq!(label(&[0, 1, 3, 4, 5], &home), "Everyone at home except Leo");
        assert_eq!(label(&[0, 1, 2, 3, 4], &home[..5]), "You, Ida, Kari and 2 others");
        assert_eq!(label(&[0, 1], &home[..3]), "You and Kari", "it says who is in it as long as that is short");
        assert_eq!(label(&[0], &home), "Only you", "the others are gone");
        let named = Circle { name: Some("Parents".into()), ..Circle::of(vec![ids[0], ids[1]]) };
        assert_eq!(Audience::Circle(named.id).label(ids[0], &home, &[named]), "Parents");
    }

    #[test]
    fn several_groups_and_people_are_called_after_them() {
        let id = Uuid::from_u128;
        let home = ["Emil Berg", "Kari Berg", "Leo", "Ida", "Ola"].map(String::from);
        let home: Vec<(Uuid, String)> = (1..).map(id).zip(home).collect();
        let group = |number, name: &str, people: &[u128]| Circle {
            id: id(number),
            name: Some(name.into()),
            ..Circle::of(people.iter().copied().map(id).collect())
        };
        let circles = [group(11, "Parents", &[1, 2]), group(12, "Football", &[1, 3])];
        let label = |groups: &[u128], besides: &[u128]| {
            let [groups, besides] = [groups, besides].map(|ids| ids.iter().copied().map(id).collect::<Vec<_>>());
            let circle = Circle { groups, besides, ..Circle::of([1, 2, 3, 4].map(id).into()) };
            circle.label(id(1), &home, &circles)
        };
        assert_eq!(label(&[11, 12], &[]), "Football and Parents");
        assert_eq!(label(&[11, 12], &[4]), "Football, Parents and Ida");
        assert_eq!(label(&[12], &[1]), "Football and you", "nobody mistakes it for the group");
        assert_eq!(label(&[12], &[2, 3, 4, 5]), "Football, Ida, Kari and 2 others");
        assert_eq!(label(&[13], &[2]), "Everyone at home except Ola", "this group is not known here any more");
    }

    #[test]
    fn whoever_comes_besides_takes_nothing_from_others() {
        let id = Uuid::from_u128;
        let circle =
            |number, people: &[u128]| Circle { id: id(number), ..Circle::of(people.iter().copied().map(id).collect()) };
        let circles = [circle(11, &[1, 2]), circle(12, &[1, 2, 3])];
        let [few, more, unknown] = [11, 12, 13].map(|number| Audience::Circle(id(number)));
        assert!(few.is_within_as_known(more, &circles) && !more.is_within_as_known(few, &circles));
        assert!(!few.is_within_as_known(unknown, &circles) && !Audience::Home.is_within_as_known(more, &circles));
        assert!(more.is_within_as_known(Audience::Home, &circles));
    }
}
