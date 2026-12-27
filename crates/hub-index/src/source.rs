use futures::future::BoxFuture;
use hub_search::Thing;
use jiff::Timestamp;
use uuid::Uuid;

use crate::Index;

/// The people who may see something. Everything that can be found belongs to exactly one of these, and each has a shelf of
/// its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Audience {
    /// Everybody who lives here.
    Home,
    /// One account, or those who are in a chat together with the AI: the id under which `hub_postgres::AccountDatabases`
    /// keeps their databases.
    Own(Uuid),
}

/// What stands on the shelf of one account is private, unless its source gives it this label. It says that the person does
/// not mind when others hear of it, such as a memory that has nothing private in it. In a circle it says nothing, because
/// nobody in there can say that for the others.
pub const OPEN: &str = "open";
/// The index gives this label to everything else there.
pub(crate) const PRIVATE: &str = "private";

/// Somebody who does not live here wrote it, such as a letter or a mail. It is what they say, and not what the family
/// knows. The source gives it this label.
pub const OUTSIDE: &str = "outside";

/// Only people find it, and the AI does not, because they do not want it to. The source gives it this label, and says the
/// same in [`Source::hidden`].
pub const HIDDEN: &str = "hidden";

/// Whether a thing is only for whoever it belongs to, once the index has marked it.
pub fn is_private(thing: &Thing) -> bool {
    thing.labels.iter().any(|label| label == PRIVATE)
}

impl Index {
    /// Says of a thing whether it is private.
    pub(crate) fn label(&self, audience: Audience, thing: &mut Thing) {
        let circles = self.0.circles.read();
        if let (Audience::Own(id), Some(circles)) = (audience, circles.as_ref())
            && circles.is_there(id)
        {
            thing.labels.retain(|label| label != OPEN);
        }
        if audience != Audience::Home && !thing.labels.iter().any(|label| label == OPEN) {
            thing.labels.push(PRIVATE.into());
        }
    }
}

/// What everything has to be like that somebody looks for.
#[derive(Debug, Clone, Default)]
pub struct Only {
    /// One of these kinds, or any if there are none.
    pub kinds: Vec<String>,
    /// It has to do with one of the ids in each of these.
    pub with: Vec<Vec<Uuid>>,
    pub from: Option<Timestamp>,
    pub until: Option<Timestamp>,
    /// All shelves that whoever looks can reach. What is on one of them can say something about what is on another, such as
    /// who is in a photo.
    pub reach: Vec<Audience>,
}

impl Only {
    /// Whether something of one of these kinds can be meant.
    pub fn is_for(&self, kinds: &[&str]) -> bool {
        self.kinds.is_empty() || self.kinds.iter().any(|kind| kinds.contains(&kind.as_str()))
    }
}

/// A part of the hub that has something to find.
///
/// It says what there is and reads it out. Whenever something is new, different or gone, it calls [`Index::changed`].
/// Everything else is the job of the index: words, meanings, order, and showing nothing that is not there any more.
///
/// What the family and each person keep in the hub's database needs no source. It is found by itself.
///
/// [`Index::changed`]: crate::Index::changed
pub trait Source: Send + Sync {
    /// Part of what a thing is called, so it never changes. Lowercase letters.
    fn name(&self) -> &'static str;

    /// Kinds of entities in the hub's database that this source tells about, so that they are not found twice.
    fn kinds(&self) -> &'static [&'static str] {
        &[]
    }

    /// Whether something here can prove what a page of the wiki says. Not so for what the AI wrote or said, because then it
    /// would prove itself right.
    fn is_evidence(&self) -> bool {
        true
    }

    /// Counts up whenever the source words the same things in another way. Everything it has is read again then, and nobody
    /// hears of it, because nothing has happened.
    fn wording(&self) -> u64 {
        0
    }

    /// Everything that these people may see, the most important or newest first, each with a number that is another one
    /// whenever something about it is different. It is asked for when the hub starts, and has to be quick.
    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>>;

    /// These things as they are now. Whatever is missing in the answer is gone, for these people at least.
    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>>;

    /// The same without what is written in them, for whoever only wants to know what they are called and what they are. A
    /// source with long texts leaves them alone here.
    fn name_them<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        self.read(audience, ids)
    }

    /// One of them for somebody who reads it, piece by piece. A source only needs this if a piece is more than one
    /// [`Part`](hub_search::Part) for the search, such as a row of a table with its columns.
    fn read_out(&self, audience: Audience, id: Uuid) -> BoxFuture<'_, anyhow::Result<Option<Thing>>> {
        Box::pin(async move { Ok(self.read(audience, &[id]).await?.pop()) })
    }

    /// Which of these are still there for these people. It is asked before anything is shown, whatever the index thinks.
    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>>;

    /// Which of these the AI must not get to see. It is asked like [`still_there`](Self::still_there), so that a change
    /// counts from that moment on.
    fn hidden<'a>(&'a self, _audience: Audience, _ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Sends this id on the way that news of changes takes, if the source hears of them from somewhere else and only a little
    /// later. When it arrives, so has everything from before it, and a search finds what was written a moment ago. `false` if
    /// there is nothing to wait for.
    fn send_mark(&self, _audience: Audience, _mark: Uuid) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async { Ok(false) })
    }

    /// What says something about these, such as their name, and is out of date when they change. Nothing if the source calls
    /// [`Index::changed`](crate::Index::changed) for them anyway.
    fn mention<'a>(&'a self, _audience: Audience, _ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// What this is connected with, for whoever looks for what has to do with it. Only what the things themselves do not say
    /// in [`Thing::with`], such as the conversations of a project.
    fn connected(&self, _audience: Audience, _id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// What is inside of these, however deep: the folders in a folder, for instance.
    fn inside<'a>(&'a self, _audience: Audience, _ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Things that fit in a way that has nothing to do with words, such as photos that show it, and how well from 0 to 1.
    /// The number has to mean the same for every question, because what is not good enough is left out.
    fn look_for<'a>(
        &'a self,
        _audience: Audience,
        _text: &'a str,
        _only: &'a Only,
    ) -> BoxFuture<'a, anyhow::Result<Vec<(Uuid, f32)>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Somebody is typing, so [`look_for`](Self::look_for) comes next. A good moment to load what it needs. It must not take
    /// any time itself.
    fn get_ready(&self) {}
}

/// Knows what things on one shelf have to do with things on another, such as an event that everybody sees with a contact
/// that only one person knows. What each of them sees can't say that, because whoever sees only one of the two must not
/// hear of it.
pub trait Across: Send + Sync {
    /// What those of these that are on this shelf belong to. That can be on any shelf.
    fn belong_to<'a>(&'a self, shelf: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>>;

    /// What those belong to whom a text names, out of everybody on these shelves.
    fn named<'a>(&'a self, shelves: &'a [Audience], text: &'a str) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>>;
}

/// What a shelf notes down for a version of a thing in a certain [`Source::wording`]. The first one leaves it as it is.
pub(crate) fn worded(version: u64, wording: u64) -> u64 {
    if wording == 0 { version } else { version_from([version, wording].map(u64::to_le_bytes)) }
}

/// Whether what a shelf has noted down is this version in the words of an older hub.
pub(crate) fn is_only_reworded(noted: u64, version: u64, wording: u64) -> bool {
    (0..wording).any(|older| worded(version, older) == noted)
}

/// A number for the version of a thing whose source has none. It is the same for as long as nothing about it changes.
pub fn version_of(thing: &Thing) -> u64 {
    let at = thing.at.map(|at| at.to_string()).unwrap_or_default();
    let labels = thing.labels.iter().map(|label| label.to_string());
    let parts = thing.parts.iter().flat_map(|part| {
        let page = part.page.unwrap_or_default().to_string();
        let id = part.id.map(|id| id.to_string()).unwrap_or_default();
        [part.name.clone().unwrap_or_default(), page, id, part.text.clone()]
    });
    let with = thing.with.iter().map(|id| id.to_string());
    let about = [thing.kind.to_string(), thing.title.clone(), thing.within.clone(), at];
    version_from(about.into_iter().chain(labels).chain(with).chain(parts))
}

/// The same from the texts that make it another one.
pub fn version_from<T: AsRef<[u8]>>(texts: impl IntoIterator<Item = T>) -> u64 {
    let mut hash = blake3::Hasher::new();
    for text in texts {
        hash.update(&text.as_ref().len().to_le_bytes());
        hash.update(text.as_ref());
    }
    hash.finalize().as_bytes().first_chunk().map_or(0, |first| u64::from_le_bytes(*first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_words_are_read_again_and_are_no_news() {
        const VERSION: u64 = 7;
        assert_eq!(worded(VERSION, 0), VERSION, "what the first hubs have noted down");
        assert_ne!(worded(VERSION, 2), worded(VERSION, 1));
        for older in [0, 1] {
            assert!(is_only_reworded(worded(VERSION, older), VERSION, 2));
            assert!(!is_only_reworded(worded(VERSION - 1, older), VERSION, 2), "something has changed as well");
        }
    }
}
