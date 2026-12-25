//! How to reach people and businesses: those outside the home, such as a doctor, and those who live here.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Audience;

/// What the hub says when contacts have to be fetched again.
pub const CONTACTS: &str = "contacts";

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
    pub audience: Audience,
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
    /// Longer notes belong into the wiki.
    pub const LONGEST: usize = 2000;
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
}

/// A file with contacts from a phone or another service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportContacts {
    pub audience: Audience,
    /// vCards, one after the other.
    pub text: String,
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
