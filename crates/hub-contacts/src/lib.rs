//! Whom people know besides those at home, and how to reach all of them.
//!
//! Everybody is a person, wherever they live, or an organization such as a school. They are entities in the database of
//! those who can see them, so the AI, the search and the wiki know them like anything else there, and know nothing of those
//! that are for somebody else. Whoever adds one is the only one who can see it, until they share it. Then it moves into the
//! database of those others. What somebody has written about them only for themselves stays with whoever wrote it.
//!
//! Everyone sees the people at home. Whoever [moves in](Contacts::move_in) stays the same person. In here, a contact is
//! whoever is not one of them.

mod cards;
mod found;
pub mod names;
mod noticing;
mod pictures;
mod routes;
mod sharing;
mod store;
mod ties;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use hub_home::{Asking, Home, HomeError, Journal, Moving, PrivateHomes, Someone, may_move, move_between, why_stays};
use hub_homes::{Homes, HomesError};
use hub_internet::Internet;
use hub_live::{Live, To};
use hub_logos::Logos;
use hub_protocol::{
    Audience, NameError, Person, clean_name,
    contacts::{
        self, Belonging, Belongs, CONTACTS, Contact, ContactsFile, EditContact, FoundContact, ImportContacts,
        ImportedContacts, Introduce, Is, Known, KnownAs, PersonWays, Way, Ways, Whom,
    },
};
use uuid::Uuid;

use cards::Card;
pub use pictures::NewPicture;
pub use routes::router;
use store::{Somebody, Store, Whose};
pub use ties::{Tie, Ties, known_in};

#[derive(Debug, thiserror::Error)]
pub enum ContactsError {
    #[error("this person does not exist")]
    NotFound,
    #[error("A name {0}")]
    Name(#[from] NameError),
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    Homes(#[from] HomesError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = ContactsError> = std::result::Result<T, E>;

/// Everybody whom the family and each person know. Cheap to clone.
#[derive(Clone)]
pub struct Contacts {
    family: Home,
    private: PrivateHomes,
    ties: Ties,
    homes: Homes,
    logos: Logos,
    internet: Internet,
    live: Live,
    journal: Journal,
    /// Held by whoever looks for logos.
    looking: Arc<tokio::sync::Mutex<()>>,
}

/// Who added it. Of the oldest ones nobody knows that, so whoever sees one of those can decide.
fn adder(contact: &Contact, me: Asking) -> Option<Uuid> {
    contact.added_by.or(Some(me.person))
}

/// What the hub needs to have contacts.
pub struct Setup {
    pub family: Home,
    pub private: PrivateHomes,
    pub ties: Ties,
    /// Contacts can live there, and have a picture of their own.
    pub homes: Homes,
    /// Finds what companies look like.
    pub logos: Logos,
    /// For what the assistant finds.
    pub internet: Internet,
    pub live: Live,
    pub journal: Journal,
}

/// Brings a database up to date. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: Home) -> Result<()> {
    store::furnish(&home).await
}

/// Every one that somebody may see has their own in it.
fn own(stores: &[Store]) -> &Store {
    stores.iter().find(|store| store.audience() == Audience::Private).unwrap_or(&stores[0])
}

/// What somebody wrote about what somebody is to them, or to an organization, on one line that is not too long. `My mother`
/// is a mother.
fn relation(words: &str) -> String {
    const LONGEST: usize = 40;
    let mut words = words.split_whitespace().peekable();
    words.next_if(|word| ["my", "our"].iter().any(|own| word.eq_ignore_ascii_case(own)));
    words.collect::<Vec<_>>().join(" ").chars().take(LONGEST).collect()
}

/// What an address is compared by. Services treat small and capital letters alike.
fn plain(address: &str) -> String {
    address.trim().to_lowercase()
}

/// Somebody who belongs to this home from now on, with what they had before.
pub struct MovedIn {
    pub person: Person,
    pub picture: Option<Vec<u8>>,
    /// Such as events. Everyone who sees one of them sees that they come.
    pub comes_to: Vec<Tie>,
}

/// Everybody whom one person knows, and by which addresses.
pub struct Everybody {
    /// The person's own contacts first, and the family last.
    all: Vec<Somebody>,
    known: HashMap<Uuid, KnownAs>,
}

impl Everybody {
    fn known(&self, one: &Somebody) -> Known {
        let relation = self.known.get(&one.id).map(|known| known.relation.clone()).unwrap_or_default();
        Known { id: one.id, name: one.name.clone(), relation, lives_here: one.lives_here }
    }

    /// Whose address this is. A name says nothing, because anybody can write any name.
    pub fn who(&self, address: &str) -> Option<Known> {
        let address = plain(address);
        // What the person said counts more than what others know.
        let said = self.known.values().find(|known| known.emails.iter().any(|way| plain(&way.value) == address));
        let said = said.and_then(|known| self.all.iter().find(|one| one.id == known.id));
        said.or_else(|| self.all.iter().find(|one| one.emails.contains(&address))).map(|one| self.known(one))
    }

    /// Whoever has this name, however its words are arranged. It is only a guess, and none if several have it.
    pub fn named(&self, name: &str) -> Option<Known> {
        let words = |name: &str| -> BTreeSet<String> {
            let words = name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
            words.map(str::to_lowercase).collect()
        };
        let name = words(name);
        let mut all = self.all.iter().filter(|one| !name.is_empty() && words(&one.name) == name);
        let one = all.next()?;
        all.all(|other| other.id == one.id).then(|| self.known(one))
    }

    /// The addresses of whoever this person calls that, by a part of the name or by what they are to them.
    pub fn called(&self, words: &str) -> Vec<String> {
        let words = plain(words);
        let words = words.strip_prefix("my ").unwrap_or(&words);
        let is_it = |one: &&Somebody| {
            let known = self.known.get(&one.id);
            one.name.to_lowercase().contains(words) || known.is_some_and(|known| plain(&known.relation) == words)
        };
        self.all.iter().filter(is_it).flat_map(|one| self.addresses(one.id)).collect()
    }

    /// The name and address of everybody. Whoever has several is in it as often.
    pub fn contacts(&self) -> Vec<(String, String)> {
        let of = |one: &Somebody| -> Vec<_> {
            self.addresses(one.id).into_iter().map(|address| (one.name.clone(), address)).collect()
        };
        self.all.iter().flat_map(of).collect()
    }

    /// All addresses of somebody.
    pub fn addresses(&self, id: Uuid) -> Vec<String> {
        let own = self.known.get(&id).into_iter().flat_map(|known| known.emails.iter().map(|way| plain(&way.value)));
        let others = self.all.iter().filter(|one| one.id == id).flat_map(|one| one.emails.iter().cloned());
        let mut all: Vec<String> = own.chain(others).collect();
        all.sort();
        all.dedup();
        all
    }
}

fn cards_in(file: &ImportContacts) -> Result<Vec<Card>> {
    let cards = cards::read(&file.text, file.audience);
    if cards.is_empty() {
        return Err(ContactsError::Refused("There are no contacts in this file. Choose a vCard file (.vcf)".into()));
    }
    Ok(cards)
}

impl Contacts {
    pub fn new(setup: Setup) -> Self {
        let Setup { family, private, ties, homes, logos, internet, live, journal } = setup;
        Self { family, private, ties, homes, logos, internet, live, journal, looking: Arc::default() }
    }

    /// What they belong to.
    pub fn ties(&self) -> &Ties {
        &self.ties
    }

    async fn store(&self, me: Asking, audience: Audience) -> Result<Store> {
        let home = match self.private.owner(audience, me.user, me.person)? {
            Some(owner) => self.private.open(owner).await?.home,
            None => self.family.clone(),
        };
        Store::open(home, audience).await
    }

    /// Every one that somebody may see, the family's first.
    async fn stores(&self, me: Asking) -> Result<Vec<Store>> {
        let mut all = vec![Store::open(self.family.clone(), Audience::Home).await?];
        for (audience, own) in self.private.reach(me.user, me.person).await? {
            all.push(Store::open(own.home, audience).await?);
        }
        Ok(all)
    }

    /// What somebody may see.
    pub async fn all(&self, me: Asking) -> Result<contacts::Contacts> {
        let stores = self.stores(me).await?;
        let mut all = Vec::new();
        for store in &stores {
            all.extend(store.contacts(None).await?);
        }
        all.sort_by_cached_key(|contact| (contact.name.to_lowercase(), contact.id));
        let known = own(&stores).known().await?;
        let belong = self.belong(&all).await?;
        Ok(contacts::Contacts { contacts: all, people: stores[0].people().await?, known, belong })
    }

    /// Who belongs to which organization, among those that somebody can see and the people at home.
    async fn belong(&self, seen: &[Contact]) -> Result<Vec<Belongs>> {
        let organizations = seen.iter().filter(|one| one.is == Is::Organization).map(|one| one.id);
        let mut belong = self.ties.belong(&organizations.collect::<Vec<_>>()).await?;
        if !belong.is_empty() {
            let at_home = self.family.people().await?;
            let people: HashSet<Uuid> =
                seen.iter().map(|one| one.id).chain(at_home.into_iter().map(|person| person.id)).collect();
            belong.retain(|one| people.contains(&one.person));
        }
        Ok(belong)
    }

    /// The same in the order in which to look for one by its id, see [`PrivateHomes::everywhere`].
    async fn stores_for_one(&self, me: Asking) -> Result<Vec<Store>> {
        let mut all = self.stores(me).await?;
        all.rotate_left(1);
        Ok(all)
    }

    /// One of those that somebody may see, and where it is.
    async fn find(&self, me: Asking, id: Uuid) -> Result<Option<(Store, Contact)>> {
        for store in self.stores_for_one(me).await? {
            if let Some(contact) = store.contact(id).await? {
                return Ok(Some((store, contact)));
            }
        }
        Ok(None)
    }

    pub async fn one(&self, me: Asking, id: Uuid) -> Result<Contact> {
        self.find(me, id).await?.map(|(_, contact)| contact).ok_or(ContactsError::NotFound)
    }

    /// Those with all of these words in what is known about them, or in what they belong to: `teacher` finds Leo's.
    pub async fn search(&self, me: Asking, text: &str) -> Result<Vec<FoundContact>> {
        let words: Vec<String> = text.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let contacts::Contacts { contacts, belong, .. } = self.all(me).await?;
        let mut names: HashMap<Uuid, String> = contacts.iter().map(|one| (one.id, one.name.clone())).collect();
        if !belong.is_empty() {
            names.extend(self.family.people().await?.into_iter().map(|person| (person.id, person.name)));
        }
        let found = contacts.into_iter().map(|contact| {
            let other = |one: &Belongs| match contact.id {
                id if id == one.person => Some(one.organization),
                id if id == one.organization => Some(one.person),
                _ => None,
            };
            let belong = belong.iter().filter_map(|one| {
                let id = other(one)?;
                Some(Belonging { id, name: names.get(&id)?.clone(), role: one.role.clone() })
            });
            FoundContact { belong: belong.collect(), contact }
        });
        let is_it = |one: &FoundContact| {
            let mut known = one.contact.words();
            one.belong.iter().for_each(|other| known += &format!("\n{}\n{}", other.name, other.role));
            let known = known.to_lowercase();
            words.iter().all(|word| known.contains(word))
        };
        Ok(found.filter(is_it).collect())
    }

    /// What those in one database are called: the family's, or that of an account or a circle. Whoever calls this has made
    /// sure that they may see it.
    pub async fn names(&self, owner: Option<Uuid>) -> Result<Vec<(Uuid, String)>> {
        let home = match owner {
            None => self.family.clone(),
            Some(owner) => match self.private.open_if_there(owner).await? {
                Some(own) => own.home,
                None => return Ok(Vec::new()),
            },
        };
        let contacts = Store::open(home, Audience::Home).await?.contacts(None).await?;
        Ok(contacts.into_iter().map(|contact| (contact.id, contact.name)).collect())
    }

    /// Changes whoever has this id, or adds them. New ones are only for whoever adds them, unless they say otherwise.
    pub async fn save(&self, me: Asking, id: Uuid, edit: EditContact) -> Result<Contact> {
        let before = self.find(me, id).await?.map(|(_, contact)| contact);
        let contact = edit.change(before.clone().unwrap_or_else(|| Contact { id, ..Contact::new() })).clean();
        let contact = Contact { name: clean_name(&contact.name)?, ..contact };
        if before.as_ref().is_some_and(|before| before.audience != contact.audience) {
            self.show_to(me, id, contact.audience).await?;
        }
        let store = self.store(me, contact.audience).await?;
        store.save(&contact).await?;
        if let Some(before) = before {
            if before.is != contact.is {
                self.ties.turned(id).await?;
            }
            if (before.is, &before.name) != (contact.is, &contact.name) {
                let now = Someone { id, name: contact.name, is: contact.is, at_home: false };
                self.private.follow(&[now]).await?;
            }
        }
        self.tell(me, contact.audience);
        store.contact(id).await?.ok_or(ContactsError::NotFound)
    }

    /// Something about them is another one that the databases don't say themselves.
    fn tell(&self, me: Asking, seen_by: Audience) {
        let to = match seen_by {
            Audience::Home => To::Everyone,
            Audience::Private => To::User(me.user),
            Audience::Circle(circle) => To::User(circle),
        };
        self.live.tell(to, CONTACTS);
    }

    /// Lets these people see them from now on, and nobody else.
    ///
    /// Whoever hides somebody again gets back everything that the others added. But whatever is about them where fewer people
    /// see it stays there: nobody agrees to show their own notes about somebody by sharing a phone number.
    pub async fn show_to(&self, me: Asking, id: Uuid, audience: Audience) -> Result<()> {
        let (from, contact) = self.find(me, id).await?.ok_or(ContactsError::NotFound)?;
        if from.audience() == audience {
            return Ok(());
        }
        may_move(self.private.circles(), adder(&contact, me), me.person, from.audience(), audience)?;
        let to = self.store(me, audience).await?;
        // What it is linked with stays where it is, and a link cannot lead there from another database.
        for thing in from.attends(id).await? {
            self.ties.change(thing, &[id], &[], me.person).await?;
        }
        let alone = from.audience() != Audience::Home && audience != Audience::Private;
        let mut rows = vec![("entities", "id", id)];
        if alone {
            rows.push((if contact.is.is_person() { "people" } else { "organizations" }, "id", id));
        }
        let moving = Moving { rows, alone, ..Moving::default() };
        move_between(from.home(), to.home(), &self.family, &moving).await?;
        self.tell(me, from.audience());
        self.tell(me, audience);
        Ok(())
    }

    /// Somebody belongs to this home from now on, with or without an account, and stays the same person. Everyone there sees
    /// them, so what is known about them here goes to where everyone finds it: their picture, and what they come to.
    pub async fn move_in(&self, me: Asking, id: Uuid) -> Result<MovedIn> {
        let contact = self.one(me, id).await?;
        if !contact.is.is_person() {
            return Err(ContactsError::Refused("An organization can't live here".into()));
        }
        let picture = match self.picture(me, id).await {
            Ok((picture, _)) => Some(picture),
            Err(ContactsError::NotFound) => None,
            Err(error) => return Err(error),
        };
        self.show_to(me, id, Audience::Home).await?;
        self.family.set_at_home(id, true).await?;
        self.private.follow(&[Someone::at_home(id, contact.name.as_str())]).await?;
        self.tell(me, Audience::Home);
        self.ties.forget_pictures(&[id]).await?;
        Ok(MovedIn { person: Person { id, name: contact.name }, picture, comes_to: self.ties.take(id).await? })
    }

    /// Somebody doesn't belong to this home any more. Everyone there still knows them.
    pub async fn move_out(&self, person: &Person) -> Result<()> {
        if !self.family.set_at_home(person.id, false).await? {
            return Err(ContactsError::NotFound);
        }
        let now = Someone { at_home: false, ..Someone::at_home(person.id, person.name.as_str()) };
        self.private.follow(&[now]).await?;
        self.live.tell(To::Everyone, CONTACTS);
        Ok(())
    }

    /// Who hears that somebody belongs to an organization: nobody who sees only one of the two.
    async fn both(&self, me: Asking, organization: Uuid, person: Uuid) -> Result<Audience> {
        let there = self.one(me, organization).await?;
        if there.is != Is::Organization {
            return Err(ContactsError::Refused("People can only belong to an organization".into()));
        }
        if self.family.person(person).await?.is_some() {
            return Ok(there.audience);
        }
        let other = self.one(me, person).await?;
        if !other.is.is_person() {
            return Err(ContactsError::Refused("Only people can belong to an organization".into()));
        }
        Ok(match (there.audience, other.audience) {
            (Audience::Home, audience) | (audience, Audience::Home) => audience,
            (one, other) if one == other => one,
            _ => Audience::Private,
        })
    }

    /// Somebody belongs to an organization, and does this there.
    pub async fn belongs(&self, me: Asking, organization: Uuid, person: Uuid, role: &str) -> Result<Belongs> {
        let seen_by = self.both(me, organization, person).await?;
        let one = Belongs { person, organization, role: relation(role) };
        self.ties.say_belongs(&one, me.person).await?;
        self.tell(me, seen_by);
        Ok(one)
    }

    pub async fn leaves(&self, me: Asking, organization: Uuid, person: Uuid) -> Result<()> {
        let seen_by = self.both(me, organization, person).await?;
        if !self.ties.leaves(organization, person).await? {
            return Err(ContactsError::NotFound);
        }
        self.tell(me, seen_by);
        Ok(())
    }

    /// Why this person can't hide it from anyone who sees it now.
    pub(crate) async fn why_stays(&self, me: Asking, id: Uuid) -> Result<Option<&'static str>> {
        let found = self.find(me, id).await?;
        Ok(found.and_then(|(_, contact)| why_stays(adder(&contact, me), me.person)))
    }

    pub async fn remove(&self, me: Asking, id: Uuid) -> Result<()> {
        for store in self.stores_for_one(me).await? {
            if store.remove(id).await? {
                self.tell(me, store.audience());
                return Ok(());
            }
        }
        Err(ContactsError::NotFound)
    }

    /// Whoever calls this has made sure that `person` may be changed.
    pub async fn save_person(&self, person: Uuid, ways: Ways) -> Result<()> {
        let family = Store::open(self.family.clone(), Audience::Home).await?;
        if family.save_person(&PersonWays { person, ways: ways.clean() }).await? {
            Ok(())
        } else {
            Err(ContactsError::NotFound)
        }
    }

    /// Says who is in a file, and changes nothing.
    pub fn look_into(file: &ImportContacts) -> Result<ContactsFile> {
        const SHOWN: usize = 100;
        let cards = cards_in(file)?;
        let count = cards.len();
        Ok(ContactsFile { count, contacts: cards.into_iter().take(SHOWN).map(|card| card.contact).collect() })
    }

    /// Reads the contacts of a phone or another service. Whoever is there already only gets what is new about them.
    pub async fn import(&self, me: Asking, file: &ImportContacts) -> Result<ImportedContacts> {
        let (mut contacts, mut photos) = (vec![], vec![]);
        for Card { contact, photo } in cards_in(file)? {
            photos.extend(photo.map(|photo| (contact.name.to_lowercase(), photo)));
            contacts.push(contact);
        }
        let store = self.store(me, file.audience).await?;
        let counts = store.import(contacts).await?;
        self.take_photos(me, &store.contacts(None).await?, photos).await?;
        Ok(counts)
    }

    /// The contacts of the family or the private ones, as a file that phones and other services can read.
    pub async fn export(&self, me: Asking, audience: Audience) -> Result<String> {
        let contacts = self.store(me, audience).await?.contacts(None).await?;
        let mut cards = vec![];
        for contact in contacts {
            let photo = match self.picture(me, contact.id).await {
                Ok((photo, _)) => Some(photo),
                Err(ContactsError::NotFound) => None,
                Err(error) => return Err(error),
            };
            cards.push(Card { contact, photo });
        }
        Ok(cards::write(&cards))
    }

    /// Everybody whom somebody knows, to ask whose an address is. What it says about relations is only for them.
    pub async fn everybody(&self, me: Asking) -> Result<Everybody> {
        let stores = self.stores(me).await?;
        let mut all = Vec::new();
        for store in stores.iter().rev() {
            all.extend(store.everybody().await?);
        }
        // The family is the first of them and the person comes next.
        all.sort_by_key(|one| match one.audience {
            Audience::Private => 0,
            Audience::Circle(_) => 1,
            Audience::Home => 2,
        });
        let known = own(&stores).known().await?;
        Ok(Everybody { all, known: known.into_iter().map(|known| (known.id, known)).collect() })
    }

    /// Somebody says whose address it is, or that it is nobody's any more, or only what somebody is to them. Nobody else
    /// hears of it.
    pub async fn introduce(&self, me: Asking, said: &Introduce) -> Result<Option<Known>> {
        let Some(address) = said.address.as_deref().map(plain) else {
            return self.relate(me, said).await;
        };
        if address.chars().any(char::is_whitespace) || !address.contains('@') || address.len() > 320 {
            return Err(ContactsError::Refused("This is not an email address".into()));
        }
        let relation = said.relation.as_deref().map(relation);
        let everybody = self.everybody(me).await?;
        let whose = match &said.who {
            None => None,
            Some(Whom::New { id, name }) => {
                if everybody.all.iter().any(|one| one.id == *id) {
                    return Err(ContactsError::NotFound);
                }
                let email = Way { label: String::new(), value: address.clone() };
                Some(Whose::New(Contact {
                    id: *id,
                    name: clean_name(name)?,
                    ways: Ways { emails: vec![email], ..Ways::default() },
                    ..Contact::new()
                }))
            }
            Some(Whom::Known(id)) => {
                let one = everybody.all.iter().find(|one| one.id == *id).ok_or(ContactsError::NotFound)?;
                Some(match one.audience == Audience::Private && !one.lives_here {
                    // Then only what they are to the person is new.
                    _ if everybody.addresses(*id).contains(&address) => Whose::Known(one.someone()),
                    true => Whose::Own(*id),
                    false => Whose::Shared(one.someone()),
                })
            }
        };
        self.store(me, Audience::Private).await?.introduce(&address, whose.as_ref(), relation.as_deref()).await?;
        let known = self.everybody(me).await?.who(&address);
        if whose.is_none() && known.is_some() {
            let words = "Others see this address too. To remove it, edit the person it belongs to on the page People";
            return Err(ContactsError::Refused(words.into()));
        }
        Ok(known)
    }

    /// Somebody says what somebody else is to them.
    async fn relate(&self, me: Asking, said: &Introduce) -> Result<Option<Known>> {
        let Some(Whom::Known(id)) = said.who else {
            return Err(ContactsError::Refused("Choose a person or an organization".into()));
        };
        let everybody = self.everybody(me).await?;
        let one = everybody.all.iter().find(|one| one.id == id).ok_or(ContactsError::NotFound)?;
        let relation = relation(said.relation.as_deref().unwrap_or_default());
        self.store(me, Audience::Private).await?.relate(&one.someone(), &relation).await?;
        Ok(Some(Known { id, name: one.name.clone(), relation, lives_here: one.lives_here }))
    }

    /// The addresses of whoever has something with `beginning` in their name or address, for whoever writes to them. Those
    /// whose name begins with it come first.
    pub async fn emails(&self, me: Asking, beginning: &str) -> Result<Vec<String>> {
        const MOST: usize = 40;
        let words = plain(beginning);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let everybody = self.everybody(me).await?;
        let mut found: Vec<(bool, String, String)> = Vec::new();
        for one in &everybody.all {
            let name = one.name.to_lowercase();
            // What they are to the person is a name as well, such as mother.
            let relation = everybody.known.get(&one.id).map(|known| plain(&known.relation)).unwrap_or_default();
            let is_named = name.contains(&words) || relation.starts_with(&words);
            for address in everybody.addresses(one.id) {
                let is_new = !found.iter().any(|(.., other)| *other == address);
                if is_new && (is_named || address.contains(&words)) {
                    found.push((!name.starts_with(&words), name.clone(), address));
                }
            }
        }
        found.sort();
        Ok(found.into_iter().map(|(.., address)| address).take(MOST).collect())
    }
}
