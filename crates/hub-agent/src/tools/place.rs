//! Where things are, the way the AI says it: at home, only with the person, or with some of the people at home.

use std::borrow::Cow;

use hub_protocol::{Audience, Person};
use hub_words::listed;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, WRITE_HOME};
use crate::{
    account::{Account, WorksFor},
    secrecy::Secrecy,
};

/// What there is to find where nobody has put anything yet.
pub const NOTHING_YET: &str = "Nothing is shared with only these people yet, so it is empty. As soon as you put something \
    there, it has the same tables as home.";

/// Who can see something. The model writes a plain text, because that is what all of them do best.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "Written")]
pub enum Place {
    /// Everyone in the household can see it, also through their AI.
    Home,
    /// Nobody but the person can reach it.
    Private,
    /// The name of a group, or of the other people in it.
    Group(String),
}

/// Several names can also come as a list, because that is how many models write them.
#[derive(Deserialize)]
#[serde(untagged)]
enum Written {
    Text(String),
    Names(Vec<String>),
}

impl From<Written> for Place {
    fn from(written: Written) -> Self {
        match written {
            Written::Text(text) => text.into(),
            Written::Names(names) => names.join(", ").into(),
        }
    }
}

impl From<String> for Place {
    fn from(text: String) -> Self {
        match text.trim().to_lowercase().as_str() {
            "home" | "everyone" | "everyone at home" => Self::Home,
            "private" => Self::Private,
            _ => Self::Group(text.trim().trim_matches(['“', '”', '"']).to_owned()),
        }
    }
}

impl JsonSchema for Place {
    fn schema_name() -> Cow<'static, str> {
        "Place".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "Who can see it. home: everyone in the household, also through their AI. private: only the \
                person you work for. Or some of the people at home and nobody else: their names besides the person's, \
                such as \"Anna\" or \"Anna, Ben\", or the name of a group."
        })
    }
}

/// A place that the hub knows, or would make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    There(Audience),
    /// Nothing is shared with only these people yet. The person is not among them.
    New(Vec<Uuid>),
}

impl Place {
    /// How it stands in the title of a call.
    pub fn title(&self, doing: &str) -> String {
        match self {
            Self::Home => format!("{doing} the family database"),
            Self::Private => format!("{doing} your private database"),
            Self::Group(name) => format!("{doing} the group database: {name}"),
        }
    }

    /// For whom something is, in the title of a call. Nothing for only the person, because that is how it is anyway.
    pub fn for_whom(place: Option<&Self>) -> String {
        match place {
            None | Some(Self::Private) => String::new(),
            Some(Self::Home) => " for everyone at home".into(),
            Some(Self::Group(name)) => format!(" for {name}"),
        }
    }

    /// Finds out what is meant. Nothing is made yet.
    pub async fn find(&self, account: &Account) -> Result<Spot, Failure> {
        let name = match self {
            Self::Home => return Ok(Spot::HOME),
            Self::Private => return Ok(Spot::There(Audience::Private)),
            Self::Group(name) => name,
        };
        let groups = account.groups.all();
        let is_called = |other: &str| other.to_lowercase() == name.to_lowercase();
        let known = groups
            .iter()
            .find(|group| group.name.as_deref().is_some_and(is_called) || Ok(group.id) == name.parse::<Uuid>());
        if let Some(group) = known {
            return Ok(Spot::There(Audience::Circle(group.id)));
        }
        let me = match &account.works_for {
            WorksFor::Person { person, .. } => *person,
            WorksFor::Group(_) => return Err(Failure("Leave out who can see it. It is for this group".into())),
            WorksFor::Chat(_) | WorksFor::Home => {
                let names = account.groups.names().await?;
                let known = names.all().iter().map(|group| names.of(Audience::Circle(group.id)));
                let known = ["home".to_owned(), "private".to_owned()].into_iter().chain(known).collect::<Vec<_>>();
                return Err(Failure(format!("There is no such group here. Use one of these: {}", known.join(", "))));
            }
        };
        let mut others = people(account, name).await?;
        others.retain(|id| *id != me);
        Ok(match account.groups.of_exactly(&others) {
            _ if others.is_empty() => Spot::There(Audience::Private),
            Some(group) => Spot::There(Audience::Circle(group.id)),
            None => Spot::New(others),
        })
    }

    /// For looking, which makes nothing.
    pub async fn there(&self, account: &Account) -> Result<Audience, Failure> {
        match self.find(account).await? {
            Spot::There(audience) => Ok(audience),
            Spot::New(_) => Err(Failure(NOTHING_YET.into())),
        }
    }
}

/// The people whose names stand there: "Anna, Ben", "Anna and Ben" or "everyone except Leo".
async fn people(account: &Account, names: &str) -> Result<Vec<Uuid>, Failure> {
    const EXCEPT: &str = "everyone except ";
    let home = account.home.home.people().await?;
    let lower = names.to_lowercase();
    let (list, is_without) = match lower.strip_prefix(EXCEPT) {
        Some(rest) => (rest, true),
        None => (lower.as_str(), false),
    };
    let mut meant = Vec::new();
    // What groups there are would be a secret itself.
    let hint = "describe_data with the database “groups” lists the groups";
    for name in list.split([',', '&', '+']).flat_map(|part| part.split(" and ")).map(str::trim) {
        if name.is_empty() {
            continue;
        }
        meant.push(called(&home, name).ok_or_else(|| {
            Failure(format!("There is no group and nobody at home called “{name}”. {}. {hint}", who_is_there(&home)))
        })?);
    }
    if is_without {
        // Whoever has no account sees nothing anyway.
        let accounts = account.hub.post.chats().map(|chats| chats.neighbours()).unwrap_or_default();
        return Ok(accounts.into_iter().map(|one| one.person).filter(|person| !meant.contains(person)).collect());
    }
    Ok(meant)
}

/// The only one with this name, or with this first name.
fn called(home: &[Person], name: &str) -> Option<Uuid> {
    let name = name.trim().to_lowercase();
    let first = |full: &str| full.split_whitespace().next().unwrap_or_default().to_owned();
    let find = |is_it: &dyn Fn(&str) -> bool| {
        let mut fits = home.iter().filter(|person| is_it(&person.name.to_lowercase())).map(|person| person.id);
        fits.next().filter(|_| fits.next().is_none())
    };
    find(&|full| full == name).or_else(|| find(&|full| first(full) == name))
}

fn who_is_there(home: &[Person]) -> String {
    let names: Vec<&str> = home.iter().map(|person| person.name.as_str()).collect();
    format!("These people are at home: {}", names.join(", "))
}

/// The one person whom a name means.
pub async fn person(account: &Account, name: &str) -> Result<Uuid, Failure> {
    let home = account.home.home.people().await?;
    called(&home, name).ok_or_else(|| Failure(format!("Nobody at home is called “{name}”. {}", who_is_there(&home))))
}

impl Spot {
    pub const HOME: Self = Self::There(Audience::Home);

    /// For changes, which need it to be there.
    pub async fn made(self, account: &Account) -> Result<Audience, Failure> {
        Ok(match self {
            Self::There(audience) => audience,
            Self::New(others) => Audience::Circle(account.groups.with(&others).await?.id),
        })
    }

    /// Whether everybody who can see what is there may know this, too.
    pub fn may_know(&self, account: &Account, secrecy: &Secrecy) -> bool {
        match self {
            Self::There(Audience::Private) => true,
            Self::There(Audience::Home) => secrecy.is_known_to(None, &account.groups),
            Self::There(Audience::Circle(id)) => {
                let people = account.groups.get(*id).map(|group| group.people);
                secrecy.is_known_to(people.as_deref(), &account.groups)
            }
            Self::New(others) => secrecy.is_known_to(Some(others), &account.groups),
        }
    }

    /// Who these are, for people.
    pub async fn who(&self, account: &Account) -> Result<String, Failure> {
        Ok(match self {
            Self::There(audience) => account.groups.names().await?.who(*audience),
            Self::New(others) => {
                let home = account.home.home.people().await?.into_iter();
                let mut names: Vec<_> =
                    home.filter(|person| others.contains(&person.id)).map(|person| person.name).collect();
                names.sort_by_key(|name| name.to_lowercase());
                listed(&names)
            }
        })
    }

    /// The permission to write there. It stays the same when the hub makes the place.
    pub(super) fn key(&self, account: &Account) -> String {
        let of_people = |mut people: Vec<Uuid>| {
            people.sort();
            format!("people:{}:write", people.iter().map(Uuid::to_string).collect::<Vec<_>>().join(","))
        };
        match (self, &account.works_for) {
            (Self::New(others), WorksFor::Person { person, .. }) => {
                of_people(others.iter().copied().chain([*person]).collect())
            }
            (Self::New(others), _) => of_people(others.clone()),
            (Self::There(Audience::Circle(id)), _) => match account.groups.get(*id) {
                Some(group) if group.name.is_none() => of_people(group.people),
                _ => format!("group:{id}:write"),
            },
            (Self::There(_), _) => WRITE_HOME.into(),
        }
    }
}

impl From<Audience> for Spot {
    fn from(audience: Audience) -> Self {
        Self::There(audience)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn names_can_be_a_list() {
        let read = |value| Place::deserialize(&value).unwrap();
        assert_eq!(read(json!(["Anna", "Ben"])), read(json!("Anna, Ben")));
        assert_eq!(read(json!(["home"])), Place::Home);
        assert!(Place::deserialize(&json!(3)).is_err());
    }
}
