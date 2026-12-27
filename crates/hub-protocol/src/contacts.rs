//! How to reach people and businesses: those outside the home, such as a doctor, and those who live here.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, mail::is_address};

/// What the hub says when contacts have to be fetched again.
pub const CONTACTS: &str = "contacts";
/// What it says when somebody said who people are to them.
pub const KNOWN: &str = "known_people";

/// What it says when a contact has another picture.
pub const PICTURES: &str = "contact_pictures";

/// The picture of a contact, for everybody who can see the contact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPicture {
    pub contact: Uuid,
    /// Another one whenever the picture is another one.
    pub version: String,
    pub from: PictureFrom,
}

/// Where the picture of a contact is from, the one that counts most first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PictureFrom {
    /// Somebody at home chose it, or it came with the contact from a phone.
    Chosen,
    /// They chose it themselves in their own home, which is connected with this one.
    Elsewhere { person: Uuid },
    /// The hub cut it out of a photo that says that they are in it.
    Photo { photo: Uuid },
    /// The assistant found it on this page.
    Page { address: String },
    /// The logo of a company, from its own website.
    Logo { site: String },
}

/// One way to reach somebody.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Way {
    /// Which one it is, such as `Work`, or nothing.
    #[serde(default)]
    pub label: String,
    /// The number, address or link itself.
    pub value: String,
}

/// All the ways to reach somebody.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ways {
    pub phones: Vec<Way>,
    pub emails: Vec<Way>,
    pub addresses: Vec<Way>,
    pub links: Vec<Way>,
}

impl Ways {
    /// Nobody has more of one kind.
    pub const MOST: usize = 20;

    pub fn is_empty(&self) -> bool {
        self.all().into_iter().all(Vec::is_empty)
    }

    /// Where they get their mail: the first address that can be one.
    pub fn email(&self) -> Option<&str> {
        self.emails.iter().map(|way| way.value.trim()).find(|address| is_address(address))
    }

    fn all(&self) -> [&Vec<Way>; 4] {
        [&self.phones, &self.emails, &self.addresses, &self.links]
    }

    fn all_mut(&mut self) -> [&mut Vec<Way>; 4] {
        [&mut self.phones, &mut self.emails, &mut self.addresses, &mut self.links]
    }

    /// Without what is empty or there twice, each on one line.
    pub fn clean(mut self) -> Self {
        for ways in self.all_mut() {
            let mut known: Vec<Way> = Vec::new();
            for way in ways.drain(..) {
                let way = Way { label: one_line(&way.label, 40), value: one_line(&way.value, 400) };
                if !way.value.is_empty() && !known.iter().any(|other| is_same(&other.value, &way.value)) {
                    known.push(way);
                }
            }
            known.truncate(Self::MOST);
            *ways = known;
        }
        self
    }

    /// Adds what is not there yet, and says whether that was anything.
    pub fn join(&mut self, others: Self) -> bool {
        let before = self.clone();
        let Self { phones, emails, addresses, links } = others;
        for (mine, theirs) in self.all_mut().into_iter().zip([phones, emails, addresses, links]) {
            mine.extend(theirs);
        }
        *self = std::mem::take(self).clean();
        *self != before
    }
}

/// The same number is written with spaces or without, and nobody cares for capitals in an address.
fn is_same(one: &str, other: &str) -> bool {
    let bare = |text: &str| {
        let text = text.chars().filter(|sign| !sign.is_whitespace() && !matches!(sign, '-' | '(' | ')'));
        text.collect::<String>().to_lowercase()
    };
    bare(one) == bare(other)
}

fn one_line(text: &str, most: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect()
}

/// Somebody outside the home, or a business.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Made by whoever adds it.
    pub id: Uuid,
    /// Only whoever added it can see it until they share it.
    pub audience: Audience,
    /// Only they can hide it again from those who see it. The hub fills it in, unless it doesn't know.
    #[serde(default)]
    pub added_by: Option<Uuid>,
    pub name: String,
    /// What the family has to do with them, such as `Leo's dentist`, and whatever else is good to know.
    #[serde(default)]
    pub about: String,
    /// It shows up in the calendar with everybody else's.
    #[serde(default)]
    pub birthday: Option<Date>,
    #[serde(flatten)]
    pub ways: Ways,
}

impl Contact {
    /// A new one without a name, only for whoever adds it.
    pub fn new() -> Self {
        Self {
            id: Uuid::now_v7(),
            audience: Audience::Private,
            added_by: None,
            name: String::new(),
            about: String::new(),
            birthday: None,
            ways: Ways::default(),
        }
    }

    /// Longer notes belong into the wiki.
    pub const LONGEST: usize = 2000;

    /// Everything that is written down about them, for whoever looks for something in it.
    pub fn words(&self) -> String {
        let ways = self.ways.all().into_iter().flatten().flat_map(|way| [way.label.as_str(), &way.value]);
        [self.name.as_str(), &self.about].into_iter().chain(ways).collect::<Vec<_>>().join("\n")
    }
}

/// What to change about a contact. Whatever is left out stays the way it is, and a whole [`Contact`] is one too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditContact {
    pub audience: Option<Audience>,
    pub name: Option<String>,
    pub about: Option<String>,
    /// `Some(None)` if they have none any more.
    #[serde(deserialize_with = "crate::given")]
    pub birthday: Option<Option<Date>>,
    pub phones: Option<Vec<Way>>,
    pub emails: Option<Vec<Way>>,
    pub addresses: Option<Vec<Way>>,
    pub links: Option<Vec<Way>>,
}

impl EditContact {
    pub fn change(self, contact: Contact) -> Contact {
        let Contact { id, audience, added_by, name, about, birthday, ways } = contact;
        Contact {
            id,
            added_by,
            audience: self.audience.unwrap_or(audience),
            name: self.name.unwrap_or(name),
            about: self.about.unwrap_or(about),
            birthday: self.birthday.unwrap_or(birthday),
            ways: Ways {
                phones: self.phones.unwrap_or(ways.phones),
                emails: self.emails.unwrap_or(ways.emails),
                addresses: self.addresses.unwrap_or(ways.addresses),
                links: self.links.unwrap_or(ways.links),
            },
        }
    }
}

/// How to reach somebody who lives here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonWays {
    pub person: Uuid,
    #[serde(flatten)]
    pub ways: Ways,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contacts {
    /// By name: those of the family and the person's own.
    pub contacts: Vec<Contact>,
    pub people: Vec<PersonWays>,
    /// What only this person knows about some of them, or about others at home.
    #[serde(default)]
    pub known: Vec<KnownAs>,
}

/// What somebody is to one person, and what only that person knows about them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownAs {
    /// Of a contact or of somebody who lives here.
    pub id: Uuid,
    /// Such as `mother`, or nothing.
    #[serde(default)]
    pub relation: String,
    /// Addresses that are not with the contact itself, because others see that.
    #[serde(default)]
    pub emails: Vec<Way>,
}

/// Whose address something is, for one person.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Known {
    /// Of a contact or of somebody who lives here.
    pub id: Uuid,
    pub name: String,
    /// What they are to this person, such as `mother`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relation: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lives_here: bool,
}

/// Somebody says whose address it is, or only what somebody is to them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Introduce {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// `None` if the address is nobody's any more.
    pub who: Option<Whom>,
    /// What they are to whoever says this, such as `mother`. Nothing leaves it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whom {
    /// Somebody who lives here, or a contact.
    Known(Uuid),
    /// A new contact, which only this person sees.
    New { id: Uuid, name: String },
}

/// A file with contacts from a phone or another service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportContacts {
    pub audience: Audience,
    /// vCards, one after the other.
    pub text: String,
}

/// What is in such a file, for somebody who decides whether they want it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactsFile {
    /// How many there are.
    pub count: usize,
    /// The first ones of them.
    pub contacts: Vec<Contact>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedContacts {
    pub added: u32,
    /// Were there already, and have something new now.
    pub updated: u32,
    /// Were there already just like that.
    pub known: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn way(label: &str, value: &str) -> Way {
        Way { label: label.into(), value: value.into() }
    }

    #[test]
    fn what_is_left_out_stays_the_way_it_is() {
        let ways = Ways { phones: vec![way("", "1")], emails: vec![way("", "nora@work.example")], ..Ways::default() };
        let nora =
            Contact { name: "Nora".into(), birthday: Some(jiff::civil::date(1990, 5, 4)), ways, ..Contact::new() };
        let edit = |text: &str| serde_json::from_str::<EditContact>(text).unwrap().change(nora.clone());
        assert_eq!(edit("{}"), nora);
        let changed = edit(r#"{ "phones": [{ "value": "2" }], "birthday": null }"#);
        assert_eq!((changed.birthday, &changed.ways.emails), (None, &nora.ways.emails));
        assert_eq!(changed.ways.phones, [way("", "2")]);
        let whole = Contact { about: "From work".into(), birthday: None, ..nora.clone() };
        assert_eq!(edit(&serde_json::to_string(&whole).unwrap()), whole);
    }

    #[test]
    fn the_same_number_is_there_only_once() {
        let mut ways =
            Ways { phones: vec![way("Work ", " +47 22 33 44 55\n"), way("", " ")], ..Ways::default() }.clean();
        assert_eq!(ways.phones, [way("Work", "+47 22 33 44 55")]);
        assert!(!ways.join(Ways { phones: vec![way("", "+4722334455")], ..Ways::default() }));
        assert!(ways.join(Ways { emails: vec![way("", "post@clinic.example")], ..Ways::default() }));
        assert!(!ways.join(Ways { emails: vec![way("Work", "Post@Clinic.example")], ..Ways::default() }));
        assert_eq!((ways.phones.len(), ways.emails.len()), (1, 1));
    }
}
