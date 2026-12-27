//! Whom people know, besides those at home, and how to reach them: other people, and organizations such as a dentist.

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

/// What somebody can be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    #[default]
    Person,
    /// Such as a doctor's office, a school, a club, a plumber or an authority.
    Organization,
}

impl Is {
    /// The kind of their entity.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Organization => "organization",
        }
    }

    pub fn is_person(&self) -> bool {
        *self == Self::Person
    }
}

/// Somebody who doesn't belong to this home, or an organization. Whoever moves in or gets an account stays the same person,
/// with the same id, and is one of the people at home from then on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Made by whoever adds it.
    pub id: Uuid,
    /// Only whoever added it can see it until they share it.
    pub audience: Audience,
    /// Only they can hide it again from those who see it. The hub fills it in, unless it doesn't know.
    #[serde(default)]
    pub added_by: Option<Uuid>,
    #[serde(default)]
    pub is: Is,
    pub name: String,
    /// What the family has to do with them, such as `Leo's dentist`, and whatever else is good to know.
    #[serde(default)]
    pub about: String,
    /// It shows up in the calendar with everybody else's. Only people have one.
    #[serde(default)]
    pub birthday: Option<Date>,
    /// When an organization is open, the way people write it there, such as `Mon–Fri 08:00–16:00`. It can have several lines.
    #[serde(default)]
    pub hours: String,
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
            is: Is::Person,
            name: String::new(),
            about: String::new(),
            birthday: None,
            hours: String::new(),
            ways: Ways::default(),
        }
    }

    /// Longer notes belong into the wiki.
    pub const LONGEST: usize = 2000;

    /// Without what only the other kind has, and without what is too long or empty.
    pub fn clean(self) -> Self {
        let short = |text: &str| text.trim().chars().take(Self::LONGEST).collect::<String>();
        let lines = |text: &str| text.lines().map(str::trim).collect::<Vec<_>>().join("\n");
        let (birthday, hours) = match self.is {
            Is::Person => (self.birthday, String::new()),
            Is::Organization => (None, short(&lines(&self.hours))),
        };
        Self { about: short(&self.about), birthday, hours, ways: self.ways.clean(), ..self }
    }

    /// Everything that is written down about them, for whoever looks for something in it.
    pub fn words(&self) -> String {
        let ways = self.ways.all().into_iter().flatten().flat_map(|way| [way.label.as_str(), &way.value]);
        [self.name.as_str(), &self.about, &self.hours].into_iter().chain(ways).collect::<Vec<_>>().join("\n")
    }
}

/// What to change about a contact. Whatever is left out stays the way it is, and a whole [`Contact`] is one too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditContact {
    pub audience: Option<Audience>,
    pub is: Option<Is>,
    pub name: Option<String>,
    pub about: Option<String>,
    pub hours: Option<String>,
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
        let Contact { id, audience, added_by, is, name, about, birthday, hours, ways } = contact;
        Contact {
            id,
            added_by,
            audience: self.audience.unwrap_or(audience),
            is: self.is.unwrap_or(is),
            name: self.name.unwrap_or(name),
            about: self.about.unwrap_or(about),
            hours: self.hours.unwrap_or(hours),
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

impl From<Contact> for EditContact {
    fn from(contact: Contact) -> Self {
        let Contact { id: _, audience, added_by: _, is, name, about, birthday, hours, ways } = contact;
        Self {
            audience: Some(audience),
            is: Some(is),
            name: Some(name),
            about: Some(about),
            hours: Some(hours),
            birthday: Some(birthday),
            phones: Some(ways.phones),
            emails: Some(ways.emails),
            addresses: Some(ways.addresses),
            links: Some(ways.links),
        }
    }
}

/// How to reach somebody at home.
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
    /// Who belongs to which organization, as far as this person can see both.
    #[serde(default)]
    pub belong: Vec<Belongs>,
}

/// Somebody belongs to an organization: Leo's teacher to the school, and Leo as well.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Belongs {
    /// Somebody at home, or anybody else.
    pub person: Uuid,
    pub organization: Uuid,
    /// What they do there, such as `teacher`, or nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
}

/// Somebody or an organization that somebody looked for, with whom or what they belong to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundContact {
    #[serde(flatten)]
    pub contact: Contact,
    /// Those who belong to it, if it is an organization. Otherwise, the organizations that they belong to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub belong: Vec<Belonging>,
}

/// The other side of [`Belongs`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Belonging {
    pub id: Uuid,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
}

/// What somebody does in an organization.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Role {
    pub role: String,
}

/// Whether somebody belongs to this home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtHome {
    pub at_home: bool,
}

/// What somebody is to one person, and what only that person knows about them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownAs {
    /// Of somebody at home, or of anybody else.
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
    /// Of somebody at home, or of anybody else.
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
    /// Somebody at home, or anybody else.
    Known(Uuid),
    /// Somebody new, whom only this person sees.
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
        let clinic = Contact { is: Is::Organization, hours: "Mon–Fri".into(), ..nora.clone() }.clean();
        assert_eq!((clinic.birthday, clinic.hours.as_str()), (None, "Mon–Fri"));
        let again = serde_json::from_str::<EditContact>(&serde_json::to_string(&nora).unwrap()).unwrap();
        assert_eq!(again.change(clinic).clean(), nora, "Whoever is a person after all has no opening hours");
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
