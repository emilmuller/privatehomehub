//! Finding somebody by name or email address, those who live here and everybody else whom whoever looks can see, and what
//! may be done with them.

use hub_protocol::{
    AccountRemoved, Audience, Me, Person, PersonSummary, Role,
    contacts::{Contact, Contacts, ImportedContacts, Is, KnownAs, Way, Ways},
    mail::is_address,
};
use hub_words::{and, capital};
use jiff::{Timestamp, Unit, civil::Date};
use uuid::Uuid;

use crate::chat::first_name;

/// Somebody to choose.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub id: Uuid,
    pub name: String,
    pub is: Is,
    /// Who can see them, if they don't live here. Everyone at home knows those who do.
    pub contact: Option<Audience>,
    /// What they have to do with the family, or the address by which somebody finds them.
    pub about: String,
}

impl Known {
    /// Whether each of these begins one of the words in the name.
    fn is_called(&self, words: &[String]) -> bool {
        let name = self.name.to_lowercase();
        words.iter().all(|word| name.split_whitespace().any(|part| part.starts_with(word)))
    }
}

impl From<&Contact> for Known {
    fn from(contact: &Contact) -> Self {
        Self {
            id: contact.id,
            name: contact.name.clone(),
            is: contact.is,
            contact: Some(contact.audience),
            about: contact.about.lines().next().unwrap_or_default().to_owned(),
        }
    }
}

impl From<&Person> for Known {
    fn from(person: &Person) -> Self {
        Self { id: person.id, name: person.name.clone(), is: Is::Person, contact: None, about: String::new() }
    }
}

/// Who can see somebody new. People are private until somebody shares them, but the whole family goes to the same dentist.
pub fn usually_seen_by(is: Is) -> Audience {
    match is {
        Is::Person => Audience::Private,
        Is::Organization => Audience::Home,
    }
}

/// Somebody whom the hub doesn't know yet.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub name: String,
    pub is: Is,
    /// If that is what somebody has entered.
    address: Option<String>,
}

impl New {
    fn read(typed: &str, is: Is) -> Self {
        // As mail programs write it: `Kari Berg <kari@example.com>`.
        let (name, address) = match typed.strip_suffix('>').and_then(|typed| typed.rsplit_once('<')) {
            Some((name, address)) => (name.trim().trim_matches('"').trim(), address.trim()),
            None => ("", typed),
        };
        let is_whole = address.rsplit_once('.').is_some_and(|(_, end)| end.len() > 1);
        match is_address(address) && is_whole {
            true if name.is_empty() => Self { name: name_in(address), is, address: Some(address.into()) },
            true => Self { name: name.into(), is, address: Some(address.into()) },
            false => Self { name: typed.into(), is, address: None },
        }
    }

    /// Who can see them until somebody says something else.
    pub fn audience(&self) -> Audience {
        usually_seen_by(self.is)
    }

    pub fn contact(self) -> Contact {
        let audience = self.audience();
        let emails = self.address.into_iter().map(|value| Way { label: String::new(), value }).collect();
        let ways = Ways { emails, ..Ways::default() };
        Contact { name: self.name, is: self.is, audience, ways, ..Contact::new() }
    }
}

/// What a row stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Known(Known),
    New(New),
}

/// Everybody whom the words that somebody has `typed` can mean, except those who are there already. Those who live here
/// come first, then other people, and then organizations. A name that nobody has can become somebody new, once the others
/// are known. With `only`, they are all people or all organizations.
pub fn find(
    typed: &str,
    at_home: &[Person],
    contacts: Option<&[Contact]>,
    without: &[Uuid],
    only: Option<Is>,
) -> Vec<Found> {
    let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    let small = typed.to_lowercase();
    let words: Vec<String> = small.split(' ').filter(|word| !word.is_empty()).map(str::to_owned).collect();
    let all = contacts.unwrap_or_default();
    // Each is there once, by the name or else by the address.
    let found = all.iter().filter_map(|contact| {
        let known = Known::from(contact);
        if known.is_called(&words) {
            return Some(known);
        }
        let way = contact.ways.emails.iter().find(|way| way.value.to_lowercase().contains(&small))?;
        Some(Known { about: way.value.clone(), ..known })
    });
    let at_home_too = at_home.iter().map(Known::from).filter(|known| known.is_called(&words));
    let is_new = |known: &Known| !without.contains(&known.id) && only.is_none_or(|only| known.is == only);
    let mut known: Vec<Known> = at_home_too.chain(found).filter(is_new).collect();
    known.sort_by_key(|known| known.is == Is::Organization);
    let mut rows: Vec<Found> = known.into_iter().map(Found::Known).collect();

    let new = New::read(&typed, only.unwrap_or_default());
    let is_there = match &new.address {
        Some(address) => all.iter().flat_map(|one| &one.ways.emails).any(|way| way.value.eq_ignore_ascii_case(address)),
        None => {
            let mut names = at_home.iter().map(|one| &one.name).chain(all.iter().map(|one| &one.name));
            names.any(|name| name.to_lowercase() == small)
        }
    };
    if !typed.is_empty() && !is_there && contacts.is_some() {
        rows.push(Found::New(new));
    }
    rows
}

/// What somebody with this address is most likely called: `Kari Berg` for `kari.berg@example.com`, and `Smile` for
/// `post@smile.example`.
fn name_in(address: &str) -> String {
    /// Whoever reads the mail of a business.
    const DESKS: [&str; 10] =
        ["info", "post", "mail", "contact", "kontakt", "hello", "hei", "office", "admin", "support"];
    let (name, domain) = address.split_once('@').unwrap_or((address, ""));
    let name = name.split('+').next().unwrap_or(name);
    let name =
        if DESKS.contains(&name.to_lowercase().as_str()) { domain.rsplit('.').nth(1).unwrap_or(domain) } else { name };
    let parts = name.split(['.', '_', '-']).map(|part| part.trim_end_matches(|sign: char| sign.is_ascii_digit()));
    let parts: Vec<String> = parts.filter(|part| !part.is_empty()).map(capital).collect();
    if parts.is_empty() { address.into() } else { parts.join(" ") }
}

/// Whether whoever was born then is a child to most services, and to the law where the family may live.
pub fn is_young(born: Date, today: Date) -> bool {
    let years = born.until((Unit::Year, today)).map(|since| since.get_years());
    years.is_ok_and(|years| years < 16)
}

/// Said of somebody who doesn't use the hub, or can't sign in any more.
pub const NO_ACCOUNT: &str = "No account";

/// What somebody is on the hub, if they do more than live there.
pub fn role_in_words(role: Role) -> Option<&'static str> {
    match role {
        Role::Owner => Some("Owner"),
        Role::Administrator => Some("Administrator"),
        Role::Child => Some("Child account"),
        Role::Member => None,
    }
}

/// Who decides for somebody, such as `Managed by you and Alice`. `me` is whoever reads it.
pub fn looked_after_by(person: &PersonSummary, people: &[PersonSummary], me: Uuid) -> Option<String> {
    let carers = people.iter().filter(|other| person.carers.contains(&other.person.id));
    let (mine, others): (Vec<_>, Vec<_>) = carers.partition(|other| other.person.id == me);
    let others = others.iter().map(|other| first_name(&other.person.name));
    Some(format!("Managed by {}", and(mine.iter().map(|_| "you").chain(others))?))
}

/// What came of an import.
pub fn imported(ImportedContacts { added, updated, known }: ImportedContacts) -> String {
    let some = [(added, "added"), (updated, "updated"), (known, "unchanged")];
    let some = some.into_iter().filter(|(number, _)| *number > 0);
    let words: Vec<_> = some.map(|(number, what)| format!("{number} {what}")).collect();
    format!("Imported: {}", words.join(", "))
}

/// What `me` may do to somebody. The hub asks the same again.
pub struct Rights<'a> {
    pub me: &'a Me,
    pub person: &'a PersonSummary,
}

impl Rights<'_> {
    fn role(&self) -> Option<Role> {
        self.person.account.as_ref().map(|account| account.role)
    }

    /// Whether I decide for them. Nobody but the people named for it does for a child that has an account.
    pub fn decides(&self) -> bool {
        let Self { me, person } = self;
        let is_carer = person.carers.contains(&me.person.id);
        person.person.id == me.person.id || is_carer || (person.account.is_none() && me.role.is_in_charge())
    }

    /// Whether I say what they may do on the hub.
    pub fn decides_role(&self) -> bool {
        self.me.role == Role::Owner && matches!(self.role(), Some(Role::Member | Role::Administrator))
    }

    /// Whether I can remove their account. Nobody removes the owner, and only the owner an administrator.
    pub fn removes_account(&self) -> bool {
        self.person.person.id != self.me.person.id
            && match self.role() {
                Some(Role::Member | Role::Child) => self.me.role.is_in_charge(),
                Some(Role::Administrator) => self.me.role == Role::Owner,
                Some(Role::Owner) | None => false,
            }
    }

    /// Whether I can delete their removed account for good, which takes some time.
    pub fn deletes_account(&self, now: Timestamp) -> bool {
        let is_time = |removed: &AccountRemoved| removed.can_be_deleted_from() <= now;
        self.me.role.is_in_charge() && self.person.removed.as_ref().is_some_and(is_time)
    }

    /// Whether I can bring back their removed account. Another one that they have by now is removed for it.
    pub fn restores_account(&self) -> bool {
        let is_free = self.person.account.is_none() || self.removes_account();
        self.me.role.is_in_charge() && self.person.removed.is_some() && is_free
    }

    /// Whether I can give them another account instead of the one that they can't sign in to. Whoever manages a child
    /// chooses a new password for it.
    pub fn replaces_account(&self) -> bool {
        self.removes_account() && self.role() != Some(Role::Child)
    }

    /// Whether there is anything to change about them.
    pub fn any(&self, now: Timestamp) -> bool {
        let about_removed = self.restores_account() || self.deletes_account(now);
        self.decides() || self.decides_role() || self.removes_account() || about_removed
    }
}

/// What only whoever looks knows about somebody.
pub fn known_as(id: Uuid, contacts: &Contacts) -> Option<&KnownAs> {
    contacts.known.iter().find(|known| known.id == id)
}

/// Such as `Your mother`, or nothing if nobody has said what they are.
pub fn your(relation: &str) -> Option<String> {
    (!relation.is_empty()).then(|| format!("Your {relation}"))
}

/// What somebody is to whoever looks, such as `Your mother`.
pub fn relation(id: Uuid, contacts: &Contacts) -> Option<String> {
    your(&known_as(id, contacts)?.relation)
}

/// The names of those whom somebody has said what they are, with that, such as Rose and `grandmother`.
pub fn relations<'a>(home: &'a [Person], contacts: &'a Contacts) -> Vec<(&'a str, &'a str)> {
    let at_home = home.iter().map(|person| (person.id, person.name.as_str()));
    let others = contacts.contacts.iter().map(|contact| (contact.id, contact.name.as_str()));
    let relation = |(id, name)| Some((name, known_as(id, contacts)?.relation.as_str()));
    at_home.chain(others).filter_map(relation).filter(|(_, relation)| !relation.is_empty()).collect()
}

/// What people call their family, in groups that mean the same. For the rest, the word that they gave as the relation has
/// to be the one they use.
const FAMILY: [&[&str]; 8] = [
    &["mother", "mom", "mum", "mommy", "mummy", "mama"],
    &["father", "dad", "daddy", "papa"],
    &["grandmother", "grandma", "granny", "gran", "nan", "nana"],
    &["grandfather", "grandpa", "granddad", "grandad"],
    &["partner", "wife", "husband", "spouse", "girlfriend", "boyfriend"],
    &["child", "children", "kid", "kids", "son", "daughter"],
    &["brother", "brothers"],
    &["sister", "sisters"],
];

/// The same words with the first names of those they are about: `grandma's phone number` becomes `Rose phone number` for
/// her grandchild. `relations` are those of whoever has written them.
pub fn by_name(words: &str, relations: &[(&str, &str)]) -> String {
    let is_same = |word: &str, relation: &str| {
        let relation = relation.to_lowercase();
        word == relation || FAMILY.iter().any(|group| group.contains(&word) && group.contains(&&*relation))
    };
    let named = |word: &str| {
        let lower = word.to_lowercase();
        let plain = lower.trim_matches(|letter: char| !letter.is_alphanumeric());
        let plain = plain.strip_suffix("'s").or(plain.strip_suffix("’s")).unwrap_or(plain);
        let of_them = relations.iter().filter(|(_, relation)| is_same(plain, relation));
        let names: Vec<_> = of_them.filter_map(|(name, _)| name.split_whitespace().next()).collect();
        if names.is_empty() { word.to_owned() } else { names.join(" ") }
    };
    words.split_whitespace().map(named).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_called_what_they_are_to_somebody() {
        let relations =
            [("Rose Hill", "grandmother"), ("Bob Berg", "Father"), ("Kari", "mormor"), ("Dr. Lie", "doctor")];
        let by_name = |words| by_name(words, &relations);
        assert_eq!(by_name("Grandma's phone number"), "Rose phone number");
        assert_eq!(by_name("dad"), "Bob");
        assert_eq!(by_name("call mormor, please"), "call Kari please");
        assert_eq!(by_name("mum birthday"), "mum birthday");
        let children = [("Emma Berg", "child"), ("Leo Berg", "son")];
        assert_eq!(super::by_name("photos of the kids", &children), "photos of the Emma Leo");
    }

    #[test]
    fn an_address_is_enough_for_somebody_new() {
        let new = |name: &str, address: Option<&str>| New {
            name: name.into(),
            is: Is::Person,
            address: address.map(str::to_owned),
        };
        let read = |typed: &str| New::read(typed, Is::Person);
        assert_eq!(read("Kari Berg"), new("Kari Berg", None));
        assert_eq!(read("kari@friends"), new("kari@friends", None));
        assert_eq!(read("kari.berg82@friends.example").name, "Kari Berg");
        assert_eq!(read("post@smile.example"), new("Smile", Some("post@smile.example")));
        assert_eq!(read("Kari <k@friends.example>"), new("Kari", Some("k@friends.example")));
        assert_eq!(name_in("82@friends.example"), "82@friends.example");
    }

    #[test]
    fn finds_by_name_or_address_and_offers_to_add_somebody() {
        let kari = New::read("Kari Berg <kb@friends.example>", Is::Person).contact();
        let contacts = [kari.clone()];
        let names = |typed: &str, contacts: Option<&[Contact]>, without: &[Uuid]| -> Vec<String> {
            let name = |found| match found {
                Found::Known(known) => format!("{} {}", known.name, known.about).trim().to_owned(),
                Found::New(new) => format!("+{}", new.name),
            };
            find(typed, &[], contacts, without, None).into_iter().map(name).collect()
        };
        assert_eq!(names("", Some(&contacts), &[]), ["Kari Berg"]);
        assert_eq!(names(" ber ", Some(&contacts), &[]), ["Kari Berg", "+ber"]);
        assert_eq!(names("kari berg", Some(&contacts), &[]), ["Kari Berg"]);
        assert_eq!(names("kb@friends.example", Some(&contacts), &[]), ["Kari Berg kb@friends.example"]);
        assert_eq!(names("kari berg", Some(&contacts), &[kari.id]), [""; 0]);
        // Until the contacts are here, nobody knows who is new.
        assert_eq!(names("Nils", None, &[]), [""; 0]);
        assert_eq!(names("Nils", Some(&contacts), &[]), ["+Nils"]);
    }
}
