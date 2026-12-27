//! What is attached to something: files, photos, emails, pages and whatever else the hub keeps, and pages on the web. It is
//! the same for everything, so an event, a task and a person have attachments in the same way.
//!
//! An attachment only refers to something and is no copy. The two can be for different people, such as a ticket out of
//! somebody's mailbox on an event that everyone at home sees. Only those who can see both learn that they belong together,
//! and nobody gets to see more than they could without it. So this is in neither of their databases, but in one that only
//! the server reads, with nothing but ids. The [`Index`] says for each who can see it and what it is called at that moment.
//!
//! Nothing has to follow when something is renamed, moved, shared or deleted. What is in the trash is not shown, and is
//! attached again when somebody restores it.

mod activity;
mod routes;
mod search;
mod store;

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use hub_home::{Home, HomeError};
use hub_index::{Index, Key, Reader, Touch, touched};
use hub_live::{Live, To};
use hub_protocol::{
    Audience,
    attachments::{
        self as protocol, ATTACHMENTS, Attachable, Attached, Attachment, ChangeAttachments, MOST_ATTACHMENTS,
        WithAttachments,
    },
    search::{Found, Named},
};
use sqlx::PgPool;
use url::Url;
use uuid::Uuid;

pub use routes::router;
use store::{Row, Store};

/// Things disappear for good without telling, so somebody looks now and then.
const BETWEEN_LOOKS: Duration = Duration::from_secs(24 * 60 * 60);
/// The search opens all shelves first.
const AFTER_START: Duration = Duration::from_secs(10 * 60);
/// Longer addresses and names are not shown anywhere.
const LONGEST: usize = 4000;

#[derive(Debug, thiserror::Error)]
pub enum AttachmentsError {
    #[error("there is no such thing")]
    NotFound,
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(String),
    #[error("nobody can say what is there: {0:#}")]
    Index(anyhow::Error),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = AttachmentsError> = std::result::Result<T, E>;

/// Cheap to clone.
#[derive(Clone)]
pub struct Attachments {
    store: Store,
    index: Index,
    /// Knows what people are called.
    home: Home,
    live: Live,
}

/// How the search knows it.
pub fn key(named: &Named) -> Key {
    Key::new(named.source.clone(), named.id)
}

/// Anything in the databases of the home, such as an event or a person.
pub fn thing(id: Uuid) -> Key {
    key(&Named::thing(id))
}

impl Attachments {
    pub async fn open(pool: PgPool, index: Index, home: Home, live: Live) -> anyhow::Result<Self> {
        Ok(Self { store: Store::open(pool).await?, index, home, live })
    }

    async fn seen(&self, reader: &Reader, keys: impl IntoIterator<Item = Key>) -> Result<HashMap<Key, Found>> {
        let keys: HashSet<Key> = keys.into_iter().collect();
        let keys: Vec<Key> = keys.into_iter().collect();
        self.index.shown(reader, &keys).await.map_err(AttachmentsError::Index)
    }

    /// What is attached to these, as far as this reader can see. Whatever has nothing is missing.
    pub async fn of(&self, reader: &Reader, things: &[Key]) -> Result<HashMap<Key, Vec<Attachment>>> {
        let rows = self.store.attached_to(things).await?;
        let seen = self.seen(reader, rows.iter().flat_map(both)).await?;
        Ok(by_thing(rows, &seen))
    }

    /// Everything that has attachments, as far as this reader can see, for whoever takes their things along.
    pub async fn all(&self, reader: &Reader) -> Result<Vec<WithAttachments>> {
        let rows = self.store.all().await?;
        let mut seen = self.seen(reader, rows.iter().flat_map(both)).await?;
        let of = by_thing(rows, &seen);
        let with = |(to, attachments)| Some(WithAttachments { thing: seen.remove(&to)?, attachments });
        let mut all: Vec<WithAttachments> = of.into_iter().filter_map(with).collect();
        all.sort_by(|one, other| (&one.thing.title, one.thing.id).cmp(&(&other.thing.title, other.thing.id)));
        Ok(all)
    }

    /// The same for one thing, which this reader has to see.
    pub async fn to(&self, reader: &Reader, to: &Key) -> Result<Vec<Attachment>> {
        self.see(reader, to).await?;
        Ok(self.of(reader, std::slice::from_ref(to)).await?.remove(to).unwrap_or_default())
    }

    /// How many things are attached to these, for a list that only says that there are some. Whatever has none is missing.
    pub async fn count(&self, reader: &Reader, things: &[Key]) -> Result<HashMap<Key, usize>> {
        let rows = self.store.attached_to(things).await?;
        let attached: Vec<Key> = rows.iter().filter_map(Row::thing).collect();
        let there = self.index.are_there(reader, &attached).await;
        let mut count = HashMap::new();
        for row in rows.iter().filter(|row| row.thing().is_none_or(|thing| there.contains(&thing))) {
            *count.entry(row.to()).or_default() += 1;
        }
        Ok(count)
    }

    /// What this is attached to, as far as this reader can see.
    pub async fn attached_to(&self, reader: &Reader, what: &Key) -> Result<Vec<Found>> {
        let rows = self.store.with(std::slice::from_ref(what)).await?;
        let mut seen = self.seen(reader, rows.iter().map(Row::to).chain([what.clone()])).await?;
        if seen.remove(what).is_none() {
            return Err(AttachmentsError::NotFound);
        }
        Ok(rows.iter().filter_map(|row| seen.remove(&row.to())).collect())
    }

    /// All that this reader can see around something.
    pub async fn around(&self, reader: &Reader, what: &Key) -> Result<protocol::Attachments> {
        Ok(protocol::Attachments {
            attachments: self.to(reader, what).await?,
            attached_to: self.attached_to(reader, what).await?,
        })
    }

    async fn see(&self, reader: &Reader, what: &Key) -> Result<Found> {
        self.seen(reader, [what.clone()]).await?.remove(what).ok_or(AttachmentsError::NotFound)
    }

    /// Whether this reader can attach all of these, for whoever saves something else before they do.
    pub async fn check(&self, reader: &Reader, change: &ChangeAttachments) -> Result<()> {
        change.add.iter().try_for_each(|what| tidy(what).map(drop))?;
        let things: HashSet<Key> = change.add.iter().filter_map(key_of).collect();
        let seen = self.seen(reader, things.iter().cloned()).await?;
        if seen.len() < things.len() { Err(AttachmentsError::NotFound) } else { Ok(()) }
    }

    /// Attaches and removes something. Whoever does it can see all of it, and `user` is their account. Returns what is
    /// different now, so without what was there already or not at all.
    pub async fn change(
        &self,
        reader: &Reader,
        user: Option<Uuid>,
        to: &Key,
        change: &ChangeAttachments,
    ) -> Result<ChangeAttachments> {
        if change.is_empty() {
            return Ok(ChangeAttachments::default());
        }
        let add: Vec<Attachable> = change.add.iter().map(tidy).collect::<Result<_>>()?;
        let things = add.iter().chain(&change.remove).filter_map(key_of);
        let seen = self.seen(reader, things.chain([to.clone()])).await?;
        let place = seen.get(to).ok_or(AttachmentsError::NotFound)?.audience;
        let is_seen = |what: &Attachable| key_of(what).is_none_or(|key| seen.contains_key(&key));
        if !add.iter().all(is_seen) {
            return Err(AttachmentsError::NotFound);
        }
        if add.iter().any(|what| key_of(what).as_ref() == Some(to)) {
            return Err(AttachmentsError::Refused("Something can't be attached to itself.".into()));
        }
        // What somebody cannot see is not theirs to remove, and they are not told that there is something.
        let remove: Vec<Attachable> = change.remove.iter().filter(|what| is_seen(what)).cloned().collect();

        let mut tx = self.store.begin().await?;
        let removed = store::remove(&mut tx, to, &remove).await?;
        let added = store::add(&mut tx, to, &add, hub_home::Doer::now().as_ref()).await?;
        if !added.is_empty() && store::count(&mut tx, to).await? > MOST_ATTACHMENTS as i64 {
            let words = format!("You can attach up to {MOST_ATTACHMENTS} items. Remove some of them first.");
            return Err(AttachmentsError::Refused(words));
        }
        store::note(&mut tx, &removed, false).await?;
        store::note(&mut tx, &added, true).await?;
        tx.commit().await?;
        self.tell(user, place, removed.iter().chain(&added), &seen);
        self.touch(to);
        let all = |rows: Vec<Row>| rows.iter().map(Row::what).collect();
        Ok(ChangeAttachments { add: all(added), remove: all(removed) })
    }

    /// Pages and files on the web that another service attaches to something and removes from it, such as a calendar that
    /// somebody connected. Nobody here does it, so there is nothing to undo. Whatever a browser cannot open is left out.
    pub async fn follow(&self, to: &Key, change: &ChangeAttachments) -> Result<()> {
        let web = |all: &[Attachable]| -> Vec<Attachable> {
            all.iter().filter(|what| key_of(what).is_none()).filter_map(|what| tidy(what).ok()).collect()
        };
        let mut tx = self.store.begin().await?;
        let removed = store::remove(&mut tx, to, &web(&change.remove)).await?;
        let mut add = web(&change.add);
        add.truncate(MOST_ATTACHMENTS.saturating_sub(store::count(&mut tx, to).await? as usize));
        let added = store::add(&mut tx, to, &add, None).await?;
        tx.commit().await?;
        if !(added.is_empty() && removed.is_empty()) {
            self.tell_everyone();
            self.touch(to);
        }
        Ok(())
    }

    /// Only those who can see an attachment hear that something about it is new.
    fn tell<'a>(
        &self,
        user: Option<Uuid>,
        place: Audience,
        rows: impl IntoIterator<Item = &'a Row>,
        seen: &HashMap<Key, Found>,
    ) {
        let what = |row: &Row| row.thing().and_then(|key| seen.get(&key)).map_or(place, |found| found.audience);
        let who: HashSet<Audience> = rows.into_iter().map(|row| place.and(what(row))).collect();
        for audience in who {
            let to = match audience {
                Audience::Home => To::Everyone,
                Audience::Circle(id) => To::User(id),
                Audience::Private => match user {
                    Some(user) => To::User(user),
                    None => continue,
                },
            };
            self.live.tell(to, ATTACHMENTS);
        }
    }

    fn touch(&self, to: &Key) {
        if let Some(source) = self.index.name_of(&to.source) {
            touched(source, to.id, Touch::Changed, None);
        }
    }

    /// Whatever is attached to `from` is attached to `to` as well, also what nobody here can see, such as when one time of a
    /// repeating event becomes an event of its own.
    pub async fn copy(&self, from: &Key, to: &Key) -> Result<()> {
        Ok(self.store.copy(from, to).await?)
    }

    /// `gone` has become a part of `stays`, such as a file that turned out to be a newer version of another one, and is in
    /// the trash. All that referred to it refers to that from now on.
    pub async fn became(&self, gone: &Key, stays: &Key) -> Result<()> {
        self.store.became(gone, stays).await?;
        self.tell_everyone();
        Ok(())
    }

    /// Undoes [`became`](Self::became): `back` is out of the trash again, with everything that referred to it.
    pub async fn apart(&self, back: &Key, stays: &Key) -> Result<()> {
        self.store.apart(back, stays).await?;
        self.tell_everyone();
        Ok(())
    }

    /// Who can see it is for the apps to find out.
    fn tell_everyone(&self) {
        self.live.tell(To::Everyone, ATTACHMENTS);
    }

    /// Forgets what has to do with things that only this account or group could see. Their databases go after this.
    pub async fn forget_owner(&self, owner: Uuid) -> Result<()> {
        let all = self.everything().await?;
        let whose = self.index.who_has(&all).await;
        let theirs = whose.into_iter().filter(|(_, who)| who[..] == [hub_index::Audience::Own(owner)]);
        let theirs: Vec<Key> = theirs.map(|(key, _)| key).collect();
        Ok(self.store.forget(&theirs).await?)
    }

    async fn everything(&self) -> Result<Vec<Key>> {
        let all = self.store.all().await?;
        let all: HashSet<Key> = all.iter().flat_map(both).collect();
        Ok(all.into_iter().collect())
    }

    /// Forgets what is gone for good, for as long as the hub runs.
    pub async fn work(self) {
        tokio::time::sleep(AFTER_START).await;
        loop {
            if let Err(error) = self.tidy().await {
                tracing::error!("Old attachments could not be cleaned up: {error}");
            }
            tokio::time::sleep(BETWEEN_LOOKS).await;
        }
    }

    async fn tidy(&self) -> Result<()> {
        let all = self.everything().await?;
        let there = self.index.who_has(&all).await;
        let missing: Vec<Key> = all.into_iter().filter(|key| !there.contains_key(key)).collect();
        Ok(self.store.tidy(&missing).await?)
    }
}

/// Nothing for a page on the web, which everybody can see who sees what it is attached to.
fn key_of(what: &Attachable) -> Option<Key> {
    match what {
        Attachable::Thing(named) => Some(key(named)),
        Attachable::Web { .. } => None,
    }
}

/// What is attached, unless it is a page on the web, and what it is attached to.
fn both(row: &Row) -> impl Iterator<Item = Key> + use<> {
    row.thing().into_iter().chain([row.to()])
}

fn by_thing(rows: Vec<Row>, seen: &HashMap<Key, Found>) -> HashMap<Key, Vec<Attachment>> {
    let mut of: HashMap<Key, Vec<Attachment>> = HashMap::new();
    for row in rows {
        let to = row.to();
        if let Some(attachment) = shown(row, seen) {
            of.entry(to).or_default().push(attachment);
        }
    }
    of
}

/// An attachment for whoever sees both.
fn shown(row: Row, seen: &HashMap<Key, Found>) -> Option<Attachment> {
    let place = seen.get(&row.to())?.audience;
    let (what, audience) = match row.what() {
        Attachable::Thing(named) => {
            let found = seen.get(&key(&named))?.clone();
            let audience = place.and(found.audience);
            (Attached::Thing(Box::new(found)), audience)
        }
        Attachable::Web { address, title } => (Attached::Web { address, title }, place),
    };
    let (by, at) = (row.added_by, row.added_at.to_jiff());
    Some(Attachment { what, audience, by, by_assistant: row.by_assistant, at })
}

/// An address that a browser can open, the way browsers write it, so that nobody attaches the same page twice.
fn tidy(what: &Attachable) -> Result<Attachable> {
    let Attachable::Web { address, title } = what else { return Ok(what.clone()) };
    let address = address.trim();
    let whole = if address.contains("://") { address.to_owned() } else { format!("https://{address}") };
    let url = Url::parse(&whole).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
    // A password in an address would be shown to everybody who sees it.
    let url = url.filter(|url| url.password().is_none() && url.as_str().len() <= LONGEST);
    let url =
        url.ok_or_else(|| AttachmentsError::Refused("This isn't a web address. Check it and try again.".into()))?;
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
    Ok(Attachable::Web { address: url.into(), title })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_one_that_a_browser_opens() {
        let address = |typed: &str| {
            let web = Attachable::Web { address: typed.into(), title: String::new() };
            match tidy(&web) {
                Ok(Attachable::Web { address, .. }) => Some(address),
                _ => None,
            }
        };
        assert_eq!(address(" norwegian.no/booking ").as_deref(), Some("https://norwegian.no/booking"));
        assert_eq!(address("HTTP://Example.com").as_deref(), Some("http://example.com/"));
        for wrong in
            ["javascript:alert(1)", "file:///C:/ticket.pdf", "https://", "https://me:secret@example.com", "a b"]
        {
            assert_eq!(address(wrong), None, "{wrong}");
        }
    }
}
