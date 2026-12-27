//! Keeps the mail here the same as at the service: [`Visit::run_errands`] tells it what somebody did here, and
//! [`Visit::look`] takes over what is new there.
//!
//! What somebody does here counts at once. As long as the service has not heard of it, nothing that it says is taken
//! over, because it speaks of a time before that.

use std::collections::{HashMap, HashSet};

use async_imap::{
    imap_proto::{BodyStructure, NameAttribute},
    types::{Fetch, Flag},
};
use data_encoding::Encoding;
use futures::{StreamExt, TryStreamExt};
use hub_protocol::mail::{FolderRole, MailFile};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    Result,
    content::{self, Content},
    server::{Mailroom, PATIENCE, Trouble},
    store::{Arrived, Errand, ErrandRow, FolderRow, FolderThere, Is, MailboxRow, Store, is_by_person, is_fresh},
};

/// How many mails come at once. In between, the hub has an ear for the person.
const BATCH: usize = 50;
/// Mails up to this size come whole, in bytes. Larger ones have files in them, and only their beginning is read.
const WHOLE: u32 = 1 << 20;
const BEGINNING: u32 = 128 << 10;
/// How much is asked for at once, in bytes.
const MOST_AT_ONCE: u32 = 8 << 20;
/// After this many tries the hub no longer insists on something, and takes over how it is at the service.
const TRIES: i32 = 5;

/// What stops a visit.
#[derive(Debug, thiserror::Error)]
pub enum Stopped {
    #[error(transparent)]
    There(#[from] Trouble),
    #[error(transparent)]
    Here(#[from] crate::MailError),
}

impl From<async_imap::error::Error> for Stopped {
    fn from(error: async_imap::error::Error) -> Self {
        Self::There(error.into())
    }
}

impl From<tokio::time::error::Elapsed> for Stopped {
    fn from(error: tokio::time::error::Elapsed) -> Self {
        Self::There(error.into())
    }
}

/// Being at the service, for one mailbox.
pub struct Visit {
    pub room: Mailroom,
    pub store: Store,
    pub mailbox: MailboxRow,
    pub can: Can,
    /// The folder that is open there.
    pub open: Option<String>,
    /// How many mails came that the hub did not have before, since somebody last looked at this.
    pub fetched: u64,
}

/// What a service knows how to do.
#[derive(Debug, Clone, Copy, Default)]
pub struct Can {
    pub idle: bool,
    pub moves: bool,
    /// It counts changes, so that nobody has to compare everything.
    pub counts: bool,
    /// It only removes the mails somebody asked it to.
    pub expunges_some: bool,
    /// Its folders are labels, and one of them has every mail. So a draft is not only in the folder for drafts.
    pub labels: bool,
}

/// How a look at a folder ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looked {
    /// It is the same here now. Whether it was before.
    Same { nothing_new: bool },
    /// There is more to fetch.
    More { left: usize },
    /// Somebody did something here meanwhile, and that comes first.
    Interrupted,
}

impl Visit {
    pub async fn begin(mut room: Mailroom, store: Store, mailbox: MailboxRow) -> Result<Self, Stopped> {
        let said = tokio::time::timeout(PATIENCE, room.capabilities()).await??;
        let can = Can {
            idle: said.has_str("IDLE"),
            moves: said.has_str("MOVE"),
            counts: said.has_str("CONDSTORE") || said.has_str("QRESYNC"),
            expunges_some: said.has_str("UIDPLUS"),
            labels: false,
        };
        Ok(Self { room, store, mailbox, can, open: None, fetched: 0 })
    }

    /// Finds out which folders there are.
    pub async fn learn_folders(&mut self) -> Result<Vec<FolderRow>, Stopped> {
        let list = async { self.room.list(Some(""), Some("*")).await?.try_collect::<Vec<_>>().await };
        let names = tokio::time::timeout(PATIENCE, list).await??;
        let there: Vec<Listed> = names
            .iter()
            .map(|name| Listed {
                path: name.name().to_owned(),
                delimiter: name.delimiter().map(str::to_owned),
                marks: name.attributes().iter().map(mark_of).collect(),
            })
            .collect();
        let there = folders(there);
        self.can.labels = there.iter().any(|folder| folder.has_all);
        self.store.set_folders(self.mailbox.id, &there).await?;
        let mut folders = self.store.folders(self.mailbox.id).await?;
        // What people look at first comes first.
        folders.sort_by_key(|folder| match folder.role() {
            Some(FolderRole::Inbox) => 0,
            Some(FolderRole::Sent) => 1,
            _ if folder.has_all => 3,
            Some(FolderRole::Spam | FolderRole::Trash) => 4,
            _ => 2,
        });
        // What somebody writes is no conversation yet. See `drafts`.
        folders.retain(|folder| folder.path.is_some() && folder.role() != Some(FolderRole::Drafts));
        Ok(folders)
    }

    pub async fn enter(&mut self, path: &str) -> Result<async_imap::types::Mailbox, Stopped> {
        self.open = None;
        let enter = async {
            match self.can.counts {
                true => self.room.select_condstore(path).await,
                false => self.room.select(path).await,
            }
        };
        let said = tokio::time::timeout(PATIENCE, enter).await??;
        self.open = Some(path.to_owned());
        Ok(said)
    }

    /// Opens a folder unless it is open.
    pub async fn be_in(&mut self, path: &str) -> Result<(), Stopped> {
        if self.open.as_deref() != Some(path) {
            self.enter(path).await?;
        }
        Ok(())
    }

    /// Opens a folder, and says whether it is different from what the hub knows.
    pub async fn has_changed(&mut self, folder: &FolderRow) -> Result<bool, Stopped> {
        let Some(path) = &folder.path else { return Ok(false) };
        let said = self.enter(path).await?;
        let state = said.highest_modseq.map(|state| state as i64).filter(|_| self.can.counts);
        Ok((folder.next_uid, folder.there, folder.state) != (said.uid_next.map(i64::from), said.exists as i32, state))
    }

    /// Takes over what is new in a folder. `closely` also compares what the service does not count.
    pub async fn look(&mut self, folder: &mut FolderRow, closely: bool) -> Result<Looked, Stopped> {
        let Some(path) = folder.path.clone() else { return Ok(Looked::Same { nothing_new: true }) };
        let said = self.enter(&path).await?;
        let validity = said.uid_validity.map(i64::from);
        let (next_uid, there) = (said.uid_next.map(i64::from), said.exists as i32);
        let state = said.highest_modseq.map(|state| state as i64).filter(|_| self.can.counts);
        if folder.validity != validity {
            self.store.forget_numbers(folder.id).await?;
            (folder.validity, folder.next_uid, folder.state) = (validity, None, None);
        }
        let is_same = next_uid.is_some() && (folder.next_uid, folder.there) == (next_uid, there);
        if is_same && folder.state == state && (state.is_some() || !closely) {
            return Ok(Looked::Same { nothing_new: true });
        }

        let known: HashMap<i64, _> =
            self.store.copies(folder.id).await?.into_iter().map(|copy| (copy.uid, copy)).collect();
        let (mut fresh, mut gone) = (vec![], vec![]);
        if !is_same || known.len() != there as usize {
            // What another program marked to be deleted is as good as gone. And whoever only began to answer has not answered.
            let ask = if self.hides_drafts(folder) { "UNDELETED UNDRAFT" } else { "UNDELETED" };
            let all = async { self.room.uid_search(ask).await };
            let all = match there {
                0 => HashSet::new(),
                _ => tokio::time::timeout(PATIENCE * 3, all).await??,
            };
            fresh = all.iter().map(|uid| i64::from(*uid)).filter(|uid| !known.contains_key(uid)).collect();
            fresh.sort_unstable_by(|a, b| b.cmp(a));
            gone =
                known.keys().copied().filter(|uid| !u32::try_from(*uid).is_ok_and(|uid| all.contains(&uid))).collect();
        }

        let hides_drafts = self.hides_drafts(folder);
        let marks = self.marks(folder.state.filter(|_| state.is_some()), hides_drafts, &known, &mut gone).await?;
        if !self.store.take_over(self.mailbox.id, folder.id, &marks, &gone).await? {
            return Ok(Looked::Interrupted);
        }

        let left = fresh.len().saturating_sub(BATCH);
        fresh.truncate(BATCH);
        if !fresh.is_empty() {
            let arrived = self.fetch(folder, &fresh).await?;
            let new = arrived.iter().filter(|one| matches!(one.is, Is::New(_))).count();
            if !self.store.take_in(&self.mailbox, folder, arrived).await? {
                return Ok(Looked::Interrupted);
            }
            self.fetched += new as u64;
        }
        if left > 0 {
            return Ok(Looked::More { left });
        }
        (folder.next_uid, folder.state, folder.there) = (next_uid, state, there);
        self.store.folder_is_current(folder).await?;
        Ok(Looked::Same { nothing_new: marks.is_empty() && gone.is_empty() && fresh.is_empty() })
    }

    /// Whether drafts turn up in a folder among the mails.
    fn hides_drafts(&self, folder: &FolderRow) -> bool {
        self.can.labels && folder.role() != Some(FolderRole::Trash)
    }

    /// What was read or flagged elsewhere, by number.
    async fn marks(
        &mut self,
        since: Option<i64>,
        hides_drafts: bool,
        known: &HashMap<i64, crate::store::CopyRow>,
        gone: &mut Vec<i64>,
    ) -> Result<Vec<(i64, bool, bool)>, Stopped> {
        if known.is_empty() {
            return Ok(vec![]);
        }
        let ask = match since {
            Some(since) => format!("(UID FLAGS) (CHANGEDSINCE {since})"),
            None => "(UID FLAGS)".into(),
        };
        let mut said = tokio::time::timeout(PATIENCE, self.room.uid_fetch("1:*", ask)).await??;
        let mut marks = vec![];
        while let Some(one) = tokio::time::timeout(PATIENCE, said.next()).await? {
            let one = one?;
            let Some(uid) = one.uid.map(i64::from) else { continue };
            if one.flags().any(|flag| flag == Flag::Deleted || hides_drafts && flag == Flag::Draft) {
                if known.contains_key(&uid) {
                    gone.push(uid);
                }
                continue;
            }
            let (seen, flagged) = flags(&one);
            if known.get(&uid).is_some_and(|copy| (copy.seen, copy.flagged) != (seen, flagged)) {
                marks.push((uid, seen, flagged));
            }
        }
        Ok(marks)
    }

    async fn fetch(&mut self, folder: &FolderRow, uids: &[i64]) -> Result<Vec<Arrived>, Stopped> {
        const ABOUT: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])";
        struct About {
            uid: u32,
            seen: bool,
            flagged: bool,
            came: Option<Timestamp>,
            size: u32,
            message_id: Option<String>,
        }
        let mut about = vec![];
        self.each(&set(uids.iter().copied()), ABOUT, |one| {
            let Some(uid) = one.uid else { return };
            let (seen, flagged) = flags(one);
            let came = one.internal_date().and_then(|date| Timestamp::from_second(date.timestamp()).ok());
            let message_id = one.header().and_then(content::message_id);
            about.push(About { uid, seen, flagged, came, size: one.size.unwrap_or_default(), message_id });
        })
        .await?;

        let ids: Vec<_> = about.iter().filter_map(|one| one.message_id.clone()).collect();
        let known = self.store.known(self.mailbox.id, folder, &ids).await?;
        let mut arrived = vec![];
        let mut wanted = vec![];
        for one in about {
            match one.message_id.as_ref().filter(|id| known.contains(*id)) {
                Some(id) => {
                    let is = Is::Known(id.clone());
                    arrived.push(Arrived { uid: one.uid.into(), seen: one.seen, flagged: one.flagged, is });
                }
                None => wanted.push(one),
            }
        }

        let sizes: Vec<_> = wanted.iter().map(|one| (one.uid, one.size)).collect();
        let mut contents = self.contents(&sizes).await?;
        for one in wanted {
            // One that nobody can read is still there, or the hub would ask for it for ever.
            let mut content = contents
                .remove(&one.uid)
                .unwrap_or_else(|| Content::unreadable(&format!("{}.{}.{}", self.mailbox.id, one.uid, one.size)));
            // The date in a mail is what its sender says. When it came is what counts, as long as they are close, so
            // that a mail with a wrong clock does not end up in another year.
            content.at = match (content.at, one.came) {
                (Some(says), Some(came))
                    if (says.duration_since(came)).abs() > jiff::SignedDuration::from_hours(48) =>
                {
                    // Whoever moved to a new service brought mails that all came on the same day.
                    Some(says.min(came))
                }
                (says, came) => says.or(came),
            };
            if !is_fresh(folder, content.at) {
                content.page = None;
            }
            let is = Is::New(Box::new(content));
            arrived.push(Arrived { uid: one.uid.into(), seen: one.seen, flagged: one.flagged, is });
        }
        // The oldest first, so that answers find what they answer.
        arrived.sort_by_key(|one| one.uid);
        Ok(arrived)
    }

    /// What is in some mails, by their numbers and sizes.
    async fn contents(&mut self, sizes: &[(u32, u32)]) -> Result<HashMap<u32, Content>, Stopped> {
        // The small ones together, and each of the large ones alone.
        let mut contents = HashMap::new();
        let (small, large): (Vec<_>, Vec<_>) = sizes.iter().partition(|(_, size)| *size <= WHOLE);
        for uids in groups(&small) {
            self.each(&set(uids), "(UID BODY.PEEK[])", |one| {
                if let (Some(uid), Some(content)) = (one.uid, one.body().and_then(content::read)) {
                    contents.insert(uid, content);
                }
            })
            .await?;
        }
        for (uid, _) in large {
            let ask = format!("(UID BODYSTRUCTURE BODY.PEEK[]<0.{BEGINNING}>)");
            self.each(&uid.to_string(), &ask, |said| {
                let Some(mut content) = said.body().and_then(content::read) else { return };
                // The rest of it is missing.
                content.page = None;
                if let Some(structure) = said.bodystructure() {
                    content.files = files(structure, &content);
                }
                contents.insert(uid, content);
            })
            .await?;
        }
        Ok(contents)
    }

    /// Reads some of the mails again that are here from a time when the hub did not see as much in them. Nothing if there
    /// are none, and otherwise whether somebody would notice.
    pub async fn read_again(&mut self, folders: &[FolderRow]) -> Result<Option<bool>, Stopped> {
        let mut old = self.store.outdated(self.mailbox.id, BATCH as i64).await?;
        let Some(first) = old.first().map(|(folder, ..)| *folder) else { return Ok(None) };
        let folder = folders.iter().find(|folder| folder.id == first);
        let Some((folder, path)) = folder.and_then(|folder| Some((folder, folder.path.as_ref()?))) else {
            return Ok(None);
        };
        old.retain(|(folder, ..)| *folder == first);
        self.be_in(path).await?;
        let mut sizes = vec![];
        let uids = set(old.iter().map(|(_, uid, ..)| *uid));
        self.each(&uids, "(UID RFC822.SIZE)", |one| {
            sizes.extend(one.uid.map(|uid| (uid, one.size.unwrap_or_default())))
        })
        .await?;
        let mut contents = self.contents(&sizes).await?;
        let mut is_other = false;
        for (_, uid, mail, is_mine) in old {
            let content = u32::try_from(uid).ok().and_then(|uid| contents.remove(&uid));
            let mut content = content.filter(|content| !is_mine || is_by_person(&self.mailbox, folder, content));
            if let Some(content) = content.as_mut().filter(|content| !is_fresh(folder, content.at)) {
                content.page = None;
            }
            is_other |= self.store.read_again(mail, content).await?;
        }
        Ok(Some(is_other))
    }

    pub async fn each(&mut self, uids: &str, ask: &str, mut take: impl FnMut(&Fetch)) -> Result<(), Stopped> {
        let mut said = tokio::time::timeout(PATIENCE, self.room.uid_fetch(uids, ask)).await??;
        while let Some(one) = tokio::time::timeout(PATIENCE * 3, said.next()).await? {
            take(&one?);
        }
        Ok(())
    }

    /// A mail as it was sent, with everything in it.
    pub async fn raw(
        &mut self,
        places: &[(String, Option<i64>)],
        message_id: &str,
    ) -> Result<Option<Vec<u8>>, Stopped> {
        for (path, uid) in places {
            self.be_in(path).await?;
            let Some(uid) = self.number(*uid, message_id).await? else { continue };
            let mut raw = None;
            self.each(&uid.to_string(), "(UID BODY.PEEK[])", |one| raw = one.body().map(<[u8]>::to_vec)).await?;
            if raw.is_some() {
                return Ok(raw);
            }
        }
        Ok(None)
    }

    /// The number of a mail in the open folder.
    pub async fn number(&mut self, known: Option<i64>, message_id: &str) -> Result<Option<i64>, Stopped> {
        if known.is_some() {
            return Ok(known);
        }
        if message_id.contains(['"', '\\']) || !message_id.is_ascii() {
            return Ok(None);
        }
        let ask = format!("HEADER Message-ID \"<{message_id}>\"");
        let found = tokio::time::timeout(PATIENCE, self.room.uid_search(ask)).await??;
        Ok(found.into_iter().max().map(i64::from))
    }

    /// Tells the service everything that somebody did here. Answers whether there was something.
    pub async fn run_errands(&mut self) -> Result<bool, Stopped> {
        let mut did_something = false;
        while let Some(errand) = self.store.next_errand(self.mailbox.id).await? {
            did_something = true;
            match self.run(&errand).await {
                Ok(()) => self.store.errand_done(errand.id).await?,
                Err(Stopped::There(trouble @ Trouble::Later(_))) => {
                    self.store.errand_failed(errand.id).await?;
                    if errand.tries + 1 >= TRIES {
                        tracing::warn!("A mail service does not do what somebody wanted: {trouble}");
                        self.store.errand_done(errand.id).await?;
                        self.store.doubt(self.mailbox.id).await?;
                    }
                    return Err(trouble.into());
                }
                Err(other) => return Err(other),
            }
        }
        Ok(did_something)
    }

    /// Deletes mails in the open folder permanently.
    pub async fn erase(&mut self, uids: &[i64]) -> Result<(), Stopped> {
        let uids = set(uids.iter().copied());
        if self.can.expunges_some {
            self.store_flags(&uids, "+FLAGS.SILENT (\\Deleted)").await?;
            return self.expunge(&uids).await;
        }
        // Without this, others that somebody only marked to be deleted would go as well. So they lose the mark for a moment.
        let others = tokio::time::timeout(PATIENCE, self.room.uid_search("DELETED")).await??;
        let others = (!others.is_empty()).then(|| set(others.into_iter().map(i64::from)));
        if let Some(others) = &others {
            self.store_flags(others, "-FLAGS.SILENT (\\Deleted)").await?;
        }
        self.store_flags(&uids, "+FLAGS.SILENT (\\Deleted)").await?;
        let gone = async { self.room.expunge().await?.try_collect::<Vec<_>>().await };
        tokio::time::timeout(PATIENCE * 3, gone).await??;
        match &others {
            Some(others) => self.store_flags(others, "+FLAGS.SILENT (\\Deleted)").await,
            None => Ok(()),
        }
    }

    async fn expunge(&mut self, uids: &str) -> Result<(), Stopped> {
        let gone = async { self.room.uid_expunge(uids).await?.try_collect::<Vec<_>>().await };
        tokio::time::timeout(PATIENCE * 3, gone).await??;
        Ok(())
    }

    async fn run(&mut self, errand: &ErrandRow) -> Result<(), Stopped> {
        match &errand.what.0 {
            Errand::Mark { folder, uid, message_id, flag, on } => {
                self.be_in(folder).await?;
                let Some(uid) = self.number(*uid, message_id).await? else { return Ok(()) };
                let sign = if *on { '+' } else { '-' };
                self.store_flags(&uid.to_string(), &format!("{sign}FLAGS.SILENT ({flag})")).await
            }
            Errand::Move { from, uid, message_id, to, keep } => {
                let to = self.path_of(*to).await?;
                let Some(to) = to.filter(|to| to != from) else { return Ok(()) };
                self.be_in(from).await?;
                let Some(uid) = self.number(*uid, message_id).await? else { return Ok(()) };
                let uids = uid.to_string();
                if self.can.moves && !keep {
                    tokio::time::timeout(PATIENCE, self.room.uid_mv(&uids, &to)).await??;
                    return Ok(());
                }
                tokio::time::timeout(PATIENCE, self.room.uid_copy(&uids, &to)).await??;
                if *keep {
                    return Ok(());
                }
                self.store_flags(&uids, "+FLAGS.SILENT (\\Deleted)").await?;
                // Without this, others that somebody only marked to be deleted would go as well. They stay marked, and
                // the service removes them when somebody says so.
                if self.can.expunges_some { self.expunge(&uids).await } else { Ok(()) }
            }
            Errand::Keep { folder } => {
                let raw = errand.raw.as_deref().unwrap_or_default();
                let keep = self.room.append(folder, Some("(\\Seen)"), None, raw);
                tokio::time::timeout(PATIENCE * 5, keep).await??;
                Ok(())
            }
            Errand::Rename { folder, name } => {
                self.leave(folder).await?;
                let path = written_name(name);
                tokio::time::timeout(PATIENCE, self.room.rename(folder, &path)).await??;
                self.store.folder_moved(self.mailbox.id, folder, &path).await?;
                Ok(())
            }
            Errand::Erase { folder, validity, mails } => {
                let said = self.enter(folder).await?;
                let is_same = said.uid_validity.map(i64::from) == *validity;
                let mut uids = vec![];
                for (uid, message_id) in mails {
                    uids.extend(self.number(uid.filter(|_| is_same), message_id).await?);
                }
                if uids.is_empty() { Ok(()) } else { self.erase(&uids).await }
            }
            Errand::RemoveLabel { folder } => {
                self.leave(folder).await?;
                tokio::time::timeout(PATIENCE, self.room.delete(folder)).await??;
                Ok(())
            }
        }
    }

    /// Services do not let go of a folder that is open.
    async fn leave(&mut self, folder: &str) -> Result<(), Stopped> {
        if self.open.as_deref() == Some(folder) { self.enter("INBOX").await.map(drop) } else { Ok(()) }
    }

    async fn store_flags(&mut self, uids: &str, what: &str) -> Result<(), Stopped> {
        let mark = async { self.room.uid_store(uids, what).await?.try_collect::<Vec<_>>().await };
        tokio::time::timeout(PATIENCE, mark).await??;
        Ok(())
    }

    /// Where a folder is at the service. One that is not there yet is made now.
    async fn path_of(&mut self, folder: Uuid) -> Result<Option<String>, Stopped> {
        let folders = self.store.folders(self.mailbox.id).await?;
        let Some(folder) = folders.iter().find(|known| known.id == folder) else { return Ok(None) };
        if folder.path.is_some() {
            return Ok(folder.path.clone());
        }
        let path = written_name(&folder.name);
        let make = async {
            self.room.create(&path).await?;
            // Some programs only show the folders that somebody wants to see.
            let _ = self.room.subscribe(&path).await;
            Ok::<_, async_imap::error::Error>(())
        };
        tokio::time::timeout(PATIENCE, make).await??;
        self.learn_folders().await?;
        let folders = self.store.folders(self.mailbox.id).await?;
        Ok(folders.into_iter().find(|known| known.id == folder.id).and_then(|folder| folder.path))
    }
}

fn flags(one: &Fetch) -> (bool, bool) {
    one.flags()
        .fold((false, false), |(seen, flagged), flag| (seen || flag == Flag::Seen, flagged || flag == Flag::Flagged))
}

/// Mails that are small enough to get them together, by their numbers and sizes.
pub fn groups(sizes: &[(u32, u32)]) -> Vec<Vec<i64>> {
    let mut groups: Vec<(u32, Vec<i64>)> = vec![];
    for &(uid, size) in sizes {
        match groups.last_mut().filter(|(all, _)| all.saturating_add(size) <= MOST_AT_ONCE) {
            Some((all, uids)) => {
                *all += size;
                uids.push(uid.into());
            }
            None => groups.push((size, vec![uid.into()])),
        }
    }
    groups.into_iter().map(|(_, uids)| uids).collect()
}

/// Numbers in the shortest form, such as `1:3,7`.
pub fn set(uids: impl IntoIterator<Item = i64>) -> String {
    let mut uids: Vec<i64> = uids.into_iter().collect();
    uids.sort_unstable();
    let mut ranges: Vec<(i64, i64)> = vec![];
    for uid in uids {
        match ranges.last_mut().filter(|(_, last)| *last + 1 == uid) {
            Some((_, last)) => *last = uid,
            None => ranges.push((uid, uid)),
        }
    }
    let write = |(first, last): &(i64, i64)| if first == last { first.to_string() } else { format!("{first}:{last}") };
    ranges.iter().map(write).collect::<Vec<_>>().join(",")
}

/// The files of a mail as the service describes them, in the order they are in it.
fn files(structure: &BodyStructure<'_>, content: &Content) -> Vec<MailFile> {
    fn walk(part: &BodyStructure<'_>, shown: &[String], files: &mut Vec<(MailFile, bool)>) {
        let (common, other) = match part {
            BodyStructure::Multipart { bodies, .. } => {
                return bodies.iter().for_each(|body| walk(body, shown, files));
            }
            BodyStructure::Basic { common, other, .. }
            | BodyStructure::Text { common, other, .. }
            | BodyStructure::Message { common, other, .. } => (common, other),
        };
        let is_text = matches!(part, BodyStructure::Text { .. });
        let is_attached = common.disposition.as_ref().is_some_and(|how| how.ty.eq_ignore_ascii_case("attachment"));
        let find = |params: &async_imap::imap_proto::BodyParams<'_>| {
            let found = params
                .iter()
                .flatten()
                .find(|(name, _)| name.eq_ignore_ascii_case("filename") || name.eq_ignore_ascii_case("name"));
            found.map(|(_, value)| content::decoded(value))
        };
        let name = common.disposition.as_ref().and_then(|how| find(&how.params)).or_else(|| find(&common.ty.params));
        if is_text && !is_attached && name.is_none() {
            return;
        }
        let mime = format!("{}/{}", common.ty.ty, common.ty.subtype).to_lowercase();
        // Base64 takes four characters for three bytes, and a line break now and then.
        let size = if is_text { other.octets.into() } else { u64::from(other.octets) * 73 / 100 };
        let index = files.len() as u32;
        let name = name.unwrap_or_else(|| format!("File {}", index + 1)).replace(['/', '\\'], "_");
        let is_in_page = content::is_in_page(&mime, other.id.as_deref(), shown);
        files.push((MailFile { index, name, mime, size }, is_in_page));
    }
    let mut found = vec![];
    walk(structure, &content.shown, &mut found);
    let is_shown =
        |(file, is_in_page): &(MailFile, bool)| !is_in_page || content::is_pasted(content.is_designed, file.size);
    found.into_iter().filter(is_shown).map(|(file, _)| file).collect()
}

/// A line of the list of folders.
struct Listed {
    path: String,
    delimiter: Option<String>,
    marks: Vec<String>,
}

fn mark_of(mark: &NameAttribute<'_>) -> String {
    match mark {
        NameAttribute::NoSelect => "noselect".into(),
        NameAttribute::All => "all".into(),
        NameAttribute::Archive => "archive".into(),
        NameAttribute::Drafts => "drafts".into(),
        NameAttribute::Flagged => "flagged".into(),
        NameAttribute::Junk => "junk".into(),
        NameAttribute::Sent => "sent".into(),
        NameAttribute::Trash => "trash".into(),
        NameAttribute::Extension(name) => name.trim_start_matches('\\').to_lowercase(),
        _ => String::new(),
    }
}

/// What services without marks call their folders, in many languages.
const NAMES: &[(FolderRole, &[&str])] = &[
    (
        FolderRole::Sent,
        &[
            "sent",
            "sent items",
            "sent messages",
            "sent mail",
            "sendt",
            "sendte elementer",
            "skickat",
            "gesendet",
            "gesendete elemente",
            "gesendete objekte",
            "envoyés",
            "éléments envoyés",
            "enviados",
            "elementos enviados",
            "inviata",
            "posta inviata",
            "verzonden",
            "verzonden items",
            "wysłane",
            "lähetetyt",
        ],
    ),
    (
        FolderRole::Drafts,
        &[
            "drafts",
            "draft",
            "utkast",
            "kladder",
            "entwürfe",
            "brouillons",
            "borradores",
            "bozze",
            "concepten",
            "rascunhos",
            "szkice",
            "luonnokset",
        ],
    ),
    (
        FolderRole::Archive,
        &["archive", "archives", "arkiv", "archiv", "archivio", "archivo", "archief", "arquivo", "arkisto"],
    ),
    (
        FolderRole::Spam,
        &[
            "spam",
            "junk",
            "junk e-mail",
            "junk email",
            "bulk mail",
            "søppelpost",
            "skräppost",
            "uønsket e-post",
            "junk-e-mail",
            "courrier indésirable",
            "correo no deseado",
            "posta indesiderata",
            "ongewenste e-mail",
            "roskaposti",
        ],
    ),
    (
        FolderRole::Trash,
        &[
            "trash",
            "deleted",
            "deleted items",
            "deleted messages",
            "bin",
            "papirkurv",
            "papperskorgen",
            "slettede elementer",
            "slettet",
            "papierkorb",
            "gelöschte elemente",
            "corbeille",
            "éléments supprimés",
            "papelera",
            "cestino",
            "prullenbak",
            "lixeira",
            "kosz",
            "roskakori",
        ],
    ),
];

/// Works out what each folder is for. Only one has each role, or nobody would know where to put things.
fn folders(there: Vec<Listed>) -> Vec<FolderThere> {
    let has = |folder: &Listed, mark: &str| folder.marks.iter().any(|known| known == mark);
    let mut taken: HashSet<FolderRole> = HashSet::new();
    let has_archive = there.iter().any(|folder| has(folder, "archive"));
    let mut roles: Vec<Option<FolderRole>> = there
        .iter()
        .map(|folder| {
            let marked = [
                ("sent", FolderRole::Sent),
                ("drafts", FolderRole::Drafts),
                ("archive", FolderRole::Archive),
                ("junk", FolderRole::Spam),
                ("trash", FolderRole::Trash),
            ];
            let role = match folder.path.eq_ignore_ascii_case("inbox") {
                true => Some(FolderRole::Inbox),
                false => marked.iter().find(|(mark, _)| has(folder, mark)).map(|(_, role)| *role),
            };
            let role = role.or_else(|| (has(folder, "all") && !has_archive).then_some(FolderRole::Archive));
            role.filter(|role| taken.insert(*role))
        })
        .collect();
    // A label is known by all of its name, because there can be a 2026 below Work and below Home.
    let has_labels = there.iter().any(|folder| has(folder, "all"));
    let names: Vec<String> = there
        .iter()
        .map(|folder| {
            let path = readable_name(&folder.path);
            if has_labels && !path.starts_with('[') {
                return path;
            }
            let short =
                folder.delimiter.as_deref().and_then(|delimiter| path.rsplit(delimiter).next().map(str::to_owned));
            short.filter(|name| !name.is_empty()).unwrap_or(path)
        })
        .collect();
    for (role, words) in NAMES {
        if taken.contains(role) {
            continue;
        }
        let fits = |at: &usize| roles[*at].is_none() && words.contains(&names[*at].to_lowercase().as_str());
        if let Some(at) = (0..there.len()).find(fits) {
            roles[at] = Some(*role);
        }
    }
    let folders = there.into_iter().zip(roles).zip(names);
    folders
        .filter(|((folder, _), _)| {
            // The ones that only show mails of other folders once more.
            !["noselect", "nonexistent", "flagged", "important"]
                .iter()
                .any(|mark| folder.marks.iter().any(|m| m == mark))
        })
        .map(|((folder, role), name)| FolderThere {
            has_all: folder.marks.iter().any(|mark| mark == "all"),
            name: if role == Some(FolderRole::Inbox) { "Inbox".into() } else { name },
            path: folder.path,
            role,
        })
        .collect()
}

static LETTERS: std::sync::LazyLock<Encoding> = std::sync::LazyLock::new(|| {
    let mut how = data_encoding::Specification::new();
    how.symbols.push_str("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,");
    how.check_trailing_bits = false;
    how.encoding().expect("the letters are right")
});

/// The opposite of [`readable_name`].
fn written_name(name: &str) -> String {
    let mut path = String::new();
    let mut special = String::new();
    let write = |special: &mut String, path: &mut String| {
        if !special.is_empty() {
            let bytes: Vec<u8> = special.encode_utf16().flat_map(u16::to_be_bytes).collect();
            *path += &format!("&{}-", LETTERS.encode(&bytes));
            special.clear();
        }
    };
    for letter in name.chars() {
        if matches!(letter, ' '..='~') {
            write(&mut special, &mut path);
            path.push(letter);
            if letter == '&' {
                path.push('-');
            }
        } else {
            special.push(letter);
        }
    }
    write(&mut special, &mut path);
    path
}

/// Folders have their names in a writing of their own (RFC 3501, 5.1.3), such as `Entw&APw-rfe`.
fn readable_name(path: &str) -> String {
    let mut name = String::new();
    let mut rest = path;
    while let Some((before, after)) = rest.split_once('&') {
        name.push_str(before);
        let Some((letters, after)) = after.split_once('-') else { return path.to_owned() };
        if letters.is_empty() {
            name.push('&');
        } else {
            let Ok(bytes) = LETTERS.decode(letters.as_bytes()) else { return path.to_owned() };
            let units = bytes.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]]));
            name.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
        }
        rest = after;
    }
    name + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(path: &str, marks: &[&str]) -> Listed {
        Listed {
            path: path.into(),
            delimiter: Some("/".into()),
            marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        }
    }

    #[test]
    fn folders_of_gmail() {
        let there = folders(vec![
            listed("INBOX", &[]),
            listed("[Gmail]", &["noselect"]),
            listed("[Gmail]/All Mail", &["all"]),
            listed("[Gmail]/Important", &["important"]),
            listed("[Gmail]/Sent Mail", &["sent"]),
            listed("[Gmail]/Starred", &["flagged"]),
            listed("Caf&AOk-s", &[]),
        ]);
        let names: Vec<_> = there.iter().map(|folder| (folder.name.as_str(), folder.role, folder.has_all)).collect();
        assert_eq!(
            names,
            [
                ("Inbox", Some(FolderRole::Inbox), false),
                ("All Mail", Some(FolderRole::Archive), true),
                ("Sent Mail", Some(FolderRole::Sent), false),
                ("Cafés", None, false),
            ]
        );
    }

    #[test]
    fn names_of_folders_can_be_written_and_read() {
        assert_eq!(written_name("Entwürfe"), "Entw&APw-rfe");
        for name in ["Work", "Skole & barn", "Økonomi 2026", "家族", "Reise ✈️ nå", "ü"] {
            assert_eq!(readable_name(&written_name(name)), name);
        }
    }

    #[test]
    fn folders_without_marks() {
        let there =
            folders(vec![listed("INBOX", &[]), listed("INBOX/Papirkurv", &[]), listed("Gel&APY-schte Elemente", &[])]);
        assert_eq!(there[1].role, Some(FolderRole::Trash));
        assert_eq!((there[2].role, there[2].name.as_str()), (None, "Gelöschte Elemente"));
    }

    #[test]
    fn numbers_in_short() {
        assert_eq!(set([3, 1, 2, 7]), "1:3,7");
    }
}
