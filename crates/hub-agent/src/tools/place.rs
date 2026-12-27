//! Where things are, the way the AI says it: at home, only with the person, or with some of the people at home.

use std::{borrow::Cow, collections::BTreeSet};

use hub_protocol::{Audience, Chosen, Circle, Person};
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
    /// The names of groups, of other people, or of both.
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
                such as \"Anna\" or \"Anna, Ben\", the name of a group, or any groups and people together, such as \
                \"Football, Parents, Anna\". Whoever joins one of the groups later sees it, too."
        })
    }
}

/// A place that the hub knows, or would make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    There(Audience),
    /// Nothing is shared with only these groups and people yet. The person is not among them.
    New(Chosen),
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
        let parts = parts(name, groups.iter().filter_map(|group| Some((group.id, group.name.as_deref()?))));
        let known = groups.iter().find(|group| match parts.as_slice() {
            [Part::Group(id)] => *id == group.id,
            _ => Ok(group.id) == name.parse::<Uuid>(),
        });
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
        let mut chosen = chosen(account, parts).await?;
        chosen.people.remove(&me);
        if chosen.is_empty() {
            return Ok(Spot::There(Audience::Private));
        }
        Ok(match account.groups.of_exactly(&chosen)? {
            Some(group) => Spot::There(Audience::Circle(group.id)),
            None => Spot::New(chosen),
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

/// One of the names that stand in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Group(Uuid),
    /// Whoever is called like this, in lower case.
    Person(String),
    /// Everyone at home but these.
    AllExcept(Vec<String>),
}

const QUOTES: [char; 4] = ['“', '”', '"', '\''];

/// Reads "Anna, Ben", "Football, Parents and Anna" or "everyone at home except Leo". The name of a group can have a comma or an
/// "and" in it, too.
fn parts<'a>(text: &str, groups: impl Iterator<Item = (Uuid, &'a str)>) -> Vec<Part> {
    const EXCEPT: [&str; 2] = ["everyone at home except ", "everyone except "];
    let mut groups: Vec<(Uuid, String)> = groups.map(|(id, name)| (id, name.to_lowercase())).collect();
    // The longest first, so that “Football” does not take the start of “Football, under 10”.
    groups.sort_by_key(|(_, name)| std::cmp::Reverse(name.len()));
    let ends = |rest: &str| {
        let rest = rest.trim_start_matches(QUOTES);
        rest.trim_start().is_empty() || rest.trim_start().starts_with([',', '&', '+']) || rest.starts_with(" and ")
    };
    let group_at = |text: &str| {
        let (id, name) = groups.iter().find(|(_, name)| text.strip_prefix(name.as_str()).is_some_and(ends))?;
        Some((Part::Group(*id), name.len()))
    };
    let text = text.to_lowercase();
    let mut rest = text.as_str();
    let mut parts = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || QUOTES.contains(&c) || ",&+".contains(c));
        let after_and = rest.strip_prefix("and ").unwrap_or(rest).trim_start_matches(QUOTES);
        if let Some((group, long)) = group_at(rest).or_else(|| group_at(after_and)) {
            rest = if group_at(rest).is_some() { &rest[long..] } else { &after_and[long..] };
            parts.push(group);
            continue;
        }
        rest = after_and;
        if rest.is_empty() {
            return parts;
        }
        if let Some(names) = EXCEPT.iter().find_map(|except| rest.strip_prefix(except)) {
            let names = names.split([',', '&', '+']).flat_map(|part| part.split(" and "));
            let names = names.map(|name| name.trim().trim_matches(QUOTES).to_owned()).filter(|name| !name.is_empty());
            parts.push(Part::AllExcept(names.collect()));
            return parts;
        }
        let end = [rest.find([',', '&', '+']), rest.find(" and ")].into_iter().flatten().min().unwrap_or(rest.len());
        parts.push(Part::Person(rest[..end].trim().trim_matches(QUOTES).to_owned()));
        rest = &rest[end..];
    }
}

/// Finds out who is meant.
async fn chosen(account: &Account, parts: Vec<Part>) -> Result<Chosen, Failure> {
    let home = account.home.home.people().await?;
    let find = |name: &str| {
        // What groups there are would be a secret itself.
        let hint = "describe_data with the database “groups” lists the groups";
        called(&home, name).ok_or_else(|| {
            Failure(format!("There is no group and nobody at home called “{name}”. {}. {hint}", who_is_there(&home)))
        })
    };
    let mut chosen = Chosen::default();
    for part in parts {
        match part {
            Part::Group(id) => _ = chosen.groups.insert(id),
            Part::Person(name) => _ = chosen.people.insert(find(&name)?),
            Part::AllExcept(names) => {
                let without = names.iter().map(|name| find(name)).collect::<Result<Vec<_>, _>>()?;
                // Whoever has no account sees nothing anyway.
                let accounts = account.hub.post.chats().map(|chats| chats.neighbours()).unwrap_or_default();
                let accounts = accounts.into_iter().map(|one| one.person);
                chosen.people.extend(accounts.filter(|person| !without.contains(person)));
            }
        }
    }
    Ok(chosen)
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
            Self::New(chosen) => Audience::Circle(account.groups.with(&chosen).await?.id),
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
            Self::New(chosen) => secrecy.is_known_to(Some(&account.groups.people(chosen)), &account.groups),
        }
    }

    /// Who these are, for people.
    pub async fn who(&self, account: &Account) -> Result<String, Failure> {
        Ok(match self {
            Self::There(audience) => account.groups.names().await?.who(*audience),
            Self::New(chosen) => account.groups.who(chosen).await?,
        })
    }

    /// The permission to write there. It stays the same when the hub makes the place.
    pub(super) fn key(&self, account: &Account) -> String {
        let of_these = |circle: &Circle| {
            let ids = |ids: &[Uuid]| {
                let ids: BTreeSet<_> = ids.iter().map(Uuid::to_string).collect();
                ids.into_iter().collect::<Vec<_>>().join(",")
            };
            match circle.groups.is_empty() {
                true => format!("people:{}:write", ids(&circle.people)),
                // It counts for whoever comes into one of the groups, as it does for a group.
                false => format!("groups:{}:people:{}:write", ids(&circle.groups), ids(&circle.besides)),
            }
        };
        match self {
            Self::New(chosen) => of_these(&account.groups.circle(chosen)),
            Self::There(Audience::Circle(id)) => match account.groups.get(*id) {
                Some(group) if group.name.is_none() => of_these(&group),
                _ => format!("group:{id}:write"),
            },
            Self::There(_) => WRITE_HOME.into(),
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

    #[test]
    fn groups_and_people_stand_in_one_list() {
        let groups = ["Football", "Football, under 10", "Mum and Dad", "Rose's birthday"];
        let id = |place: usize| Uuid::from_u128(place as u128);
        let read = |text| parts(text, groups.iter().enumerate().map(|(place, name)| (id(place), *name)));
        let group = |place| Part::Group(id(place));
        let person = |name: &str| Part::Person(name.into());
        assert_eq!(read("football"), [group(0)]);
        assert_eq!(read("Football, Anna Berg and Ben"), [group(0), person("anna berg"), person("ben")]);
        assert_eq!(read("Football, under 10, Mum and Dad, and Anna"), [group(1), group(2), person("anna")]);
        assert_eq!(read("“Rose's birthday” & “Football”"), [group(3), group(0)]);
        assert_eq!(read("Anna and Mum and Dad"), [person("anna"), group(2)]);
        assert_eq!(read("Footballers"), [person("footballers")]);
        let all_but = |names: &[&str]| Part::AllExcept(names.iter().map(|name| (*name).to_owned()).collect());
        assert_eq!(read("everyone except Leo and Anna"), [all_but(&["leo", "anna"])]);
        assert_eq!(read("Everyone at home except Leo"), [all_but(&["leo"])]);
        assert_eq!(read(" , "), []);
    }
}
