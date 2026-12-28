//! Everything a device knows about its chats. It never waits for the network: `messenger` asks it what to send, and
//! tells it what came back.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::Arc,
    time::Duration,
};

use hub_crypto::{account::AccountKey, locker::Locker, secret::random_bytes};
use hub_protocol::{Bytes, Circle, Era, HubKey, chats::*, known::More};
use hub_tasks::Instant;
use jiff::{SignedDuration, Timestamp};
use openmls_traits::OpenMlsProvider;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Error,
    content::{Content, Event, Item, What},
    envelope::{self, Purpose},
    group::{Changed, Device, Opened, Secret, is_signed_by, new_device_keys},
    growing,
    identity::{Address, Certificate},
    signals::{Heard, Signals},
    state::{ChatKind, ChatState, Emblem, HomeGroup, MeetingLink, Member, MemberRole, Photo},
    store::Store,
    view::{self, ChatView, Names, View},
    whereabouts::{self, Following, ForAi, Position, Positions, Share, Shares, Sharing},
};

/// Keys are renewed at least this often in a chat that is in use, so that whoever stole them is locked out again.
const RENEW_AFTER: SignedDuration = SignedDuration::from_hours(7 * 24);

/// Whoever changes a group has this long to tell its chat. Then the chat says who it was. After that, anybody does it.
const THEIR_TURN: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRow {
    pub id: Uuid,
    pub state: ChatState,
    /// The number of the newest letter this device has dealt with.
    pub cursor: i64,
    /// The number of the letter after which the group is as this device knows it.
    #[serde(default)]
    pub epoch: u64,
    /// The era of the hub that keeps the chat, when this device last heard of it.
    #[serde(default)]
    era: Option<Uuid>,
    /// Whether that hub went back to a backup after this device came into the chat.
    #[serde(default)]
    went_back: bool,
    /// What the chat was like when this device lost track of it. If nobody has changed it since, it becomes that again.
    #[serde(default)]
    lost: Option<ChatState>,
    /// What the hub last said about it.
    pub hub: Option<Chat>,
    pub gone: bool,
    /// Members who asked to be taken out.
    leaving: Vec<Address>,
    /// Not on the hub yet.
    pub start: Option<NewChat>,
    /// The hub does not take [`start`](Self::start) before there is permission for it.
    #[serde(default)]
    needs_permission: bool,
    /// With this letter the device came in, and it may not have arrived yet.
    pub joining: Option<NewLetter>,
    /// This change is waiting for the hub to accept it.
    pub changing: Option<NewLetter>,
    /// [`ChatState::changed`] of a change that somebody made who may not. If the chat is still like that, `lost` is what it
    /// was before.
    #[serde(default)]
    refused: Option<Timestamp>,
    renewed: Timestamp,
    /// When this device first knew of the chat.
    pub since: Timestamp,
    /// The newest letter the person has seen on this device.
    pub read: i64,
}

/// Something a person did that has not reached the hub yet. It survives closing the app.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    /// Becomes the id of the letter.
    pub id: Uuid,
    pub chat: Uuid,
    pub at: Timestamp,
    pub task: Task,
    /// Sent exactly like this until the hub answers, because it may have arrived.
    pub sealed: Option<NewLetter>,
    pub failed: bool,
    /// The hub has lost it, and it is already among what was said, in this spot.
    #[serde(default)]
    again: Option<Spot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Say(Content),
    Change(Wish),
}

/// How somebody wants to change a chat. It is applied to whatever the chat is like when its turn comes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wish {
    Rename(String),
    /// Has a photo or an emoji stand for the group, or nothing but those in it.
    Show(Emblem),
    Add(Vec<Address>),
    /// Lets people of this home in who are in the group whose chat it is. Whoever has no app with keys yet comes in once
    /// they do.
    Bring(Vec<Uuid>),
    Remove(Address),
    MakeAdmin(Address),
    /// Wants the AI of a home in the chat, or not. It comes in once somebody of every home in the chat wants it, and goes
    /// as soon as one person does not.
    Ai {
        home: HubKey,
        on: bool,
    },
    /// Lets people without an account join calls with this link and no other, or nobody any more.
    Link(Option<MeetingLink>),
    /// Makes a new key for calls and signals, if the group has not changed more often than this.
    NewKey(u64),
}

/// A message for one person rather than for their devices, signed by the device that sends it.
#[derive(Serialize, Deserialize)]
struct SignedCopy {
    certificate: Certificate,
    device_key: Bytes,
    content: Bytes,
    signature: Bytes,
}

fn copy_message(chat: Uuid, letter: Uuid, content: &[u8]) -> Vec<u8> {
    [b"private home hub chat copy v1", chat.as_bytes().as_slice(), letter.as_bytes(), content].concat()
}

pub struct Core {
    device: Device,
    store: Store,
    archive_key: Locker,
    pub contacts: Arc<Vec<Contact>>,
    /// The groups at home that this person is in. `None` until the hub has said so for the first time.
    groups: Option<Vec<Circle>>,
    /// When this device heard of the newest change of each, if it was there when that happened.
    heard: HashMap<Uuid, Instant>,
    rows: HashMap<Uuid, ChatRow>,
    items: HashMap<Uuid, BTreeMap<(i64, Uuid), Item>>,
    /// Where each letter is, to notice what is here already.
    known: HashMap<Uuid, i64>,
    jobs: BTreeMap<u64, Job>,
    pub archive_after: i64,
    /// The era of the hub of this home, when this device last asked for the archive.
    era: Option<Uuid>,
    views: HashMap<Uuid, Arc<ChatView>>,
    shares: HashMap<Uuid, Shares>,
    positions: Positions,
    signals: Signals,
    growing: growing::Heard,
    /// Chats whose view has to be made anew.
    stale: HashSet<Uuid>,
    /// Photos of this person that do not stand for a chat any more, with those chats. The hub does not need to keep them.
    pub replaced: Vec<(Uuid, Uuid)>,
}

impl ChatRow {
    /// Those outside the home, if this person needs permission to be in a chat with them. The hub may know of somebody
    /// who has come in since.
    pub fn locked_for(&self, me: Address) -> Option<Vec<Address>> {
        let all: Vec<Address> = match &self.hub {
            Some(hub) if hub.is_locked => hub.members.iter().map(|member| member.address).collect(),
            None if self.needs_permission => self.state.addresses(),
            _ => return None,
        };
        Some(all.into_iter().filter(|who| who.home != me.home).collect())
    }
}

impl Core {
    pub fn open(file: &Path, me: Address, device: Uuid, account_key: &AccountKey) -> Result<Self, Error> {
        let mut store = Store::open(file, &account_key.derive("chat memory"))?;
        let keys: Option<(Bytes, Bytes)> = store.single("device")?;
        let (private, public) = match &keys {
            Some((private, public)) => (private.0.clone(), public.0.clone()),
            None => new_device_keys()?,
        };
        let mut device = Device::new(me, device, account_key, (private.clone(), public.clone()))?;
        store.load_keys(&device.provider.storage().values)?;
        if keys.is_none() {
            store.save(&device.provider.storage().values, |changes| {
                changes.set_single("device", &(Bytes(private), Bytes(public)))
            })?;
        }
        let rows: HashMap<Uuid, ChatRow> = store.chats()?.into_iter().map(|row: ChatRow| (row.id, row)).collect();
        for row in rows.values() {
            device.set_epoch(row.id, row.epoch);
        }
        let mut core = Self {
            device,
            archive_key: Locker::new(&account_key.derive("chat archive")),
            contacts: store.single::<Vec<Contact>>("contacts")?.unwrap_or_default().into(),
            groups: store.single("groups")?,
            heard: HashMap::new(),
            stale: rows.keys().copied().collect(),
            rows,
            items: HashMap::new(),
            known: HashMap::new(),
            jobs: store.jobs()?.into_iter().collect(),
            archive_after: store.single("archive_after")?.unwrap_or_default(),
            era: store.single("era")?,
            views: HashMap::new(),
            shares: HashMap::new(),
            positions: Positions::default(),
            signals: Signals::default(),
            growing: growing::Heard::default(),
            replaced: Vec::new(),
            store,
        };
        for item in core.store.items()? {
            core.remember(item.read_again());
        }
        Ok(core)
    }

    pub fn me(&self) -> Address {
        self.device.identity.address
    }

    pub fn identity(&self) -> PublicIdentity {
        self.device.identity.public()
    }

    pub fn row(&self, chat: Uuid) -> Option<&ChatRow> {
        self.rows.get(&chat)
    }

    pub fn chat_ids(&self) -> Vec<Uuid> {
        self.rows.values().filter(|row| !row.gone).map(|row| row.id).collect()
    }

    /// Writes down chats and jobs together with the keys, then marks what has to be drawn anew.
    fn save(
        &mut self,
        chats: &[Uuid],
        change: impl FnOnce(&mut crate::store::Changes<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let rows = &self.rows;
        self.store.save(&self.device.provider.storage().values, |changes| {
            for row in chats.iter().filter_map(|chat| rows.get(chat)) {
                changes.set_chat(row.id, row)?;
            }
            change(changes)
        })?;
        self.stale.extend(chats);
        Ok(())
    }

    fn remember(&mut self, item: Item) {
        self.growing.forget(item.chat, item.letter);
        if let Some(number) = self.known.insert(item.letter, item.number) {
            self.items.entry(item.chat).or_default().remove(&(number, item.letter));
        }
        self.items.entry(item.chat).or_default().insert((item.number, item.letter), item);
    }

    /// Whether a letter is here in readable form.
    fn has(&self, chat: Uuid, letter: Uuid) -> bool {
        let item = self.known.get(&letter).and_then(|number| self.items.get(&chat)?.get(&(*number, letter)));
        item.is_some_and(|item| item.what != What::Unreadable)
    }

    // What to see

    pub fn view(&mut self, online: bool) -> View {
        for chat in std::mem::take(&mut self.stale) {
            self.follow_shares(chat);
            let Some(row) = self.rows.get(&chat) else { continue };
            let outline = self.outline(row).map(|state| ChatRow { state, ..row.clone() });
            let row = outline.as_ref().unwrap_or(row);
            let (me, group) = (self.device.identity.address, self.group_of(row));
            let coming = self.jobs.values().filter(|job| job.chat == chat && !job.failed);
            let coming = coming.filter_map(|job| match &job.task {
                Task::Change(Wish::Bring(people)) => Some(people.iter().copied()),
                _ => None,
            });
            let names = Names { contacts: &self.contacts, row, me, group, coming: coming.flatten().collect() };
            let nothing = BTreeMap::new();
            let items = self.items.get(&chat).unwrap_or(&nothing);
            let jobs = self.jobs.values().filter(|job| job.chat == chat && job.again.is_none());
            let view = view::chat(&names, items, jobs, self.shares.get(&chat).unwrap_or(&Shares::new()));
            if self.views.get(&chat).is_none_or(|before| **before != view) {
                self.views.insert(chat, view.into());
            }
        }
        let now = Timestamp::now();
        let with_growing = |chat: &Arc<ChatView>| {
            let growing = self.growing.of(chat.id, now);
            match growing.is_empty() {
                true => chat.clone(),
                false => Arc::new(view::with_growing(chat, growing)),
            }
        };
        let there = self.views.values().filter(|chat| !self.is_put_away(chat.id));
        let mut chats: Vec<_> = there.map(with_growing).collect();
        chats.sort_by_key(|chat| (!chat.options.pinned, std::cmp::Reverse(chat.at), chat.id));
        View { contacts: self.contacts.clone(), chats, online }
    }

    // Where people are

    /// Finds out who shares where they are in a chat, from what was said there.
    fn follow_shares(&mut self, chat: Uuid) {
        let Some(row) = self.rows.get(&chat) else { return };
        let me = self.device.identity.address;
        let device = self.device.certificate.device;
        let mut following = Following { chat, me, device, shares: Shares::new() };
        for item in self.items.get(&chat).into_iter().flat_map(BTreeMap::values) {
            if let What::Said(content) = &item.what {
                following.hear(item.letter, item.at, item.from, content);
            }
        }
        for job in self.jobs.values().filter(|job| job.chat == chat && !job.failed) {
            if let Task::Say(content) = &job.task {
                following.hear(job.id, job.at, me, content);
            }
        }
        for known in following.shares.values_mut() {
            known.sharing.stopped |= row.gone || row.state.member(known.sharing.from).is_none();
        }
        self.shares.insert(chat, following.shares);
        let now = Timestamp::now();
        let shares = &self.shares;
        self.positions
            .keep(|share| shares.values().any(|all| all.get(&share).is_some_and(|known| !known.sharing.is_over(now))));
    }

    /// Everything that is shared at this moment.
    pub fn sharing(&self) -> impl Iterator<Item = &Sharing> {
        self.sharing_at(Timestamp::now())
    }

    pub fn sharing_at(&self, now: Timestamp) -> impl Iterator<Item = &Sharing> {
        let all = self.shares.values().flat_map(|shares| shares.values());
        all.map(|known| &known.sharing).filter(move |sharing| !sharing.is_over(now))
    }

    fn goes_on(&self, chat: Uuid, share: Uuid) -> Result<&whereabouts::Known, Error> {
        let known = self.shares.get(&chat).and_then(|shares| shares.get(&share));
        known.filter(|known| !known.sharing.is_over(Timestamp::now())).ok_or(Error::NotInChat)
    }

    /// Something to say about a share. Everybody else ignores it if it is not this person's.
    fn mine(&self, chat: Uuid, share: Uuid) -> Result<&Sharing, Error> {
        Some(&self.goes_on(chat, share)?.sharing).filter(|sharing| sharing.from == self.me()).ok_or(Error::NotInChat)
    }

    /// Begins to share where this device is, with everybody in the chat.
    pub fn share(&mut self, chat: Uuid, until: Option<Timestamp>, with_ai: bool) -> Result<Uuid, Error> {
        let row = self.rows.get(&chat).filter(|row| !row.gone).ok_or(Error::NotInChat)?;
        let people = row.state.members.iter().filter(|member| member.role != MemberRole::Ai);
        let people: Vec<Address> = people.map(|member| member.address).collect();
        let id = Uuid::now_v7();
        let share = self.new_share(chat, id, until, with_ai, &people)?;
        self.add_job_as(id, chat, Task::Say(Content::Location(share)))
    }

    fn new_share(
        &self,
        chat: Uuid,
        share: Uuid,
        until: Option<Timestamp>,
        with_ai: bool,
        people: &[Address],
    ) -> Result<Share, Error> {
        let state = &self.rows.get(&chat).ok_or(Error::NotInChat)?.state;
        let members = state.members.iter().filter(|member| people.contains(&member.address));
        Ok(Share {
            until,
            device: self.device.certificate.device,
            signer: self.device.public_key().to_vec().into(),
            key: whereabouts::new_key(self.device.provider.crypto(), chat, share, members)?,
            with_ai,
        })
    }

    /// Lets people see it who came into the chat later. Only the device that shares can do that.
    pub fn share_with(&mut self, chat: Uuid, share: Uuid, people: &[Address]) -> Result<(), Error> {
        let sharing = self.mine(chat, share)?;
        if !sharing.is_from_here {
            return Err(Error::NotInChat);
        }
        let (until, with_ai, mut all) = (sharing.until, sharing.with_ai, sharing.seen_by.clone());
        all.extend(people);
        let with = self.new_share(chat, share, until, with_ai, &all)?;
        self.add_job(chat, Task::Say(Content::LocationAgain { share, with }))?;
        self.follow_shares(chat);
        Ok(())
    }

    /// Goes on until another time. Any device of this person can say so.
    pub fn share_until(&mut self, chat: Uuid, share: Uuid, until: Option<Timestamp>) -> Result<(), Error> {
        self.mine(chat, share)?;
        self.add_job(chat, Task::Say(Content::LocationUntil { share, until })).map(drop)
    }

    /// Lets the AI of the home know it too, or not any more. Any device of this person can say so.
    pub fn share_with_ai(&mut self, chat: Uuid, share: Uuid, with_ai: bool) -> Result<(), Error> {
        self.mine(chat, share)?;
        self.add_job(chat, Task::Say(Content::LocationForAi { share, with_ai })).map(drop)
    }

    pub fn stop_sharing(&mut self, chat: Uuid, share: Uuid) -> Result<(), Error> {
        self.mine(chat, share)?;
        self.add_job(chat, Task::Say(Content::LocationEnds { share })).map(drop)
    }

    /// The shares that this device has to say its position for.
    pub fn shared_from_here(&self) -> impl Iterator<Item = &Sharing> {
        self.sharing().filter(|sharing| sharing.is_from_here)
    }

    /// Makes a new key if somebody who has the current one is not in the chat any more. Returns whether that has to be
    /// sent before the next position.
    pub fn renew_share(&mut self, chat: Uuid, share: Uuid) -> Result<bool, Error> {
        let state = &self.rows.get(&chat).ok_or(Error::NotInChat)?.state;
        let sharing = &self.goes_on(chat, share)?.sharing;
        let is_here = |who: &Address| state.member(*who).is_some();
        if sharing.seen_by.iter().all(is_here) {
            return Ok(false);
        }
        self.share_with(chat, share, &[])?;
        Ok(true)
    }

    pub fn seal_position(&mut self, chat: Uuid, share: Uuid, position: &Position) -> Result<NewPosition, Error> {
        let epoch = self.device.epoch(chat)?;
        let known = self.goes_on(chat, share)?.clone();
        let mut sealed = self.positions.seal(&self.device, &known, epoch, position)?;
        // A home without an AI has nobody to tell.
        if known.sharing.with_ai
            && let Some(ai) = self.contacts.iter().find(|contact| contact.is_ai() && contact.identity.is_some())
        {
            let ai = self.new_member(ai.address, MemberRole::Ai)?;
            let crypto = self.device.provider.crypto();
            sealed.for_ai = Some(whereabouts::seal_for_ai(crypto, &ai, &known.sharing, position)?);
        }
        Ok(sealed)
    }

    /// Only for the AI of the home.
    pub fn open_for_ai(&self, chat: Uuid, share: Uuid, sealed: &Sealed) -> Result<ForAi, Error> {
        whereabouts::open_for_ai(self.device.provider.crypto(), &self.device.identity, chat, share, sealed)
    }

    /// Opens a position that is new. `None` for one this person may not see, or that is known already.
    pub fn open_position(&mut self, sealed: &SealedPosition) -> Result<Option<Position>, Error> {
        let Ok(known) = self.goes_on(sealed.chat, sealed.share).cloned() else { return Ok(None) };
        if !known.sharing.can_see {
            return Ok(None);
        }
        self.positions.open(&self.device, &known, sealed)
    }

    // Right now

    /// Whether the hub knows the group as this device has it.
    fn is_settled(&mut self, chat: Uuid) -> bool {
        self.device.is_in(chat)
            && self.rows.get(&chat).is_some_and(|row| !row.gone && row.start.is_none() && row.joining.is_none())
    }

    /// Whether this device has opened everything that the hub has of the chat.
    pub fn has_all_of(&mut self, chat: Uuid) -> bool {
        let row = self.rows.get(&chat);
        let has_all = row.is_some_and(|row| row.hub.as_ref().is_some_and(|hub| hub.last <= row.cursor));
        has_all && self.is_settled(chat)
    }

    pub fn seal_signal(&mut self, chat: Uuid, data: &[u8], about: Option<Uuid>) -> Result<NewSignal, Error> {
        if !self.is_settled(chat) {
            return Err(Error::NotInChat);
        }
        self.signals.seal(&mut self.device, chat, data, about)
    }

    pub fn open_signal(&mut self, sealed: &SealedSignal) -> Result<Heard, Error> {
        self.signals.open(&mut self.device, sealed)
    }

    /// Somebody writes something that everybody sees grow. Only the AI does that.
    pub fn hear_growing(&mut self, heard: &Heard) -> Result<(), Error> {
        let state = self.rows.get(&heard.chat).map(|row| &row.state);
        let is_ai = |who: Address| state.is_some_and(|state| state.is_ai(who));
        let known = &self.known;
        let is_here = |letter: Uuid| known.contains_key(&letter);
        // People only see what is said. AIs also wait for each other.
        let waits = is_ai(self.device.identity.address);
        if is_ai(heard.from) && self.growing.hear(heard.chat, heard.from, &heard.data, waits, is_here) {
            return Ok(());
        }
        Err(Error::Forged("an answer that makes no sense"))
    }

    /// When the first of the things that somebody writes is gone without any news.
    pub fn next_growing_end(&self, now: Timestamp) -> Option<Timestamp> {
        self.growing.next_end(now)
    }

    /// Whether this device has yet to hear of the change after which the signal was sent.
    pub fn is_ahead(&mut self, sealed: &SealedSignal) -> bool {
        !self.is_settled(sealed.chat) || self.device.epoch(sealed.chat).is_ok_and(|epoch| epoch < sealed.epoch)
    }

    pub fn call_key(&mut self, chat: Uuid, call: Uuid) -> Result<(u64, Secret), Error> {
        if !self.is_settled(chat) {
            return Err(Error::NotInChat);
        }
        self.device.call_key(chat, call)
    }

    // What the hub says

    pub fn set_contacts(&mut self, contacts: Vec<Contact>) -> Result<(), Error> {
        if *self.contacts != contacts {
            self.contacts = contacts.into();
            let contacts = self.contacts.clone();
            self.save(&[], |changes| changes.set_single("contacts", &*contacts))?;
            self.stale.extend(self.rows.keys());
        }
        Ok(())
    }

    pub fn set_groups(&mut self, groups: Vec<Circle>) -> Result<(), Error> {
        if self.groups.as_ref() == Some(&groups) {
            return Ok(());
        }
        // What happened before this device was there is nobody's turn any more.
        if let Some(before) = self.groups.replace(groups) {
            let is_news = |group: &&Circle| {
                before.iter().find(|one| one.id == group.id).is_none_or(|one| one.changed != group.changed)
            };
            let now = Instant::now();
            self.heard.extend(self.groups.iter().flatten().filter(is_news).map(|group| (group.id, now)));
        }
        let groups = self.groups.clone();
        self.save(&[], |changes| changes.set_single("groups", &groups))?;
        let is_about_them = |row: &&ChatRow| row.state.group.is_some() || row.state.members.is_empty();
        self.stale.extend(self.rows.values().filter(is_about_them).map(|row| row.id));
        Ok(())
    }

    pub fn set_chats(&mut self, chats: Vec<Chat>) -> Result<(), Error> {
        let mut changed = Vec::new();
        let mut lost = Vec::new();
        let there: HashSet<Uuid> = chats.iter().map(|chat| chat.id).collect();
        for chat in chats {
            let row = self.rows.entry(chat.id).or_insert_with(|| ChatRow {
                id: chat.id,
                // Only until the door is open.
                state: ChatState {
                    kind: ChatKind::Group,
                    title: String::new(),
                    emoji: String::new(),
                    photo: None,
                    members: Vec::new(),
                    asked: Vec::new(),
                    link: None,
                    group: None,
                    changed: Timestamp::UNIX_EPOCH,
                    needs: Vec::new(),
                    newer: More::new(),
                },
                cursor: 0,
                epoch: 0,
                era: None,
                went_back: false,
                lost: None,
                hub: None,
                gone: false,
                leaving: Vec::new(),
                start: None,
                needs_permission: false,
                joining: None,
                changing: None,
                refused: None,
                renewed: Timestamp::now(),
                since: Timestamp::now(),
                read: 0,
            });
            if let Some(era) = &chat.era
                && let Some(known) = row.era.replace(era.id)
                && let Some(since) = era.lost_since(known)
            {
                row.went_back = true;
                lost.push((chat.id, since));
            }
            if row.hub.as_ref() != Some(&chat) || row.gone {
                row.gone = false;
                row.hub = Some(chat);
                changed.push(row.id);
            }
        }
        // Somebody took this person out of these.
        for row in self.rows.values_mut().filter(|row| !row.gone && row.start.is_none() && !there.contains(&row.id)) {
            row.gone = true;
            row.joining = None;
            row.changing = None;
            changed.push(row.id);
            self.device.forget(row.id)?;
        }
        if changed.is_empty() {
            return Ok(());
        }
        let jobs: Vec<(u64, Job)> = lost
            .into_iter()
            .flat_map(|(chat, since)| self.said_since(chat, since))
            .zip(self.next_job_number()..)
            .map(|(job, number)| (number, job))
            .collect();
        self.save(&changed, |changes| jobs.iter().try_for_each(|(number, job)| changes.set_job(*number, job)))?;
        self.jobs.extend(jobs);
        Ok(())
    }

    /// What this person said in a chat and the hub has lost. It has to go out once more, because some may not have it.
    /// For everybody else it is still the same.
    fn said_since(&self, chat: Uuid, since: Timestamp) -> Vec<Job> {
        let me = self.me();
        let items = self.items.get(&chat).into_iter().flat_map(BTreeMap::values);
        let mine = items.filter(|item| item.from == me && item.at >= since);
        let mine = mine.filter(|item| !self.jobs.values().any(|job| job.id == item.letter));
        mine.filter_map(|item| match &item.what {
            What::Said(content) => Some(Job {
                id: item.letter,
                chat,
                at: item.at,
                task: Task::Say(item.exact.clone().map_or_else(|| content.clone(), Content::Unknown)),
                sealed: None,
                failed: false,
                again: Some(Spot { number: item.number, at: item.at }),
            }),
            _ => None,
        })
        .collect()
    }

    fn next_job_number(&self) -> u64 {
        self.jobs.last_key_value().map_or(1, |(number, _)| number + 1)
    }

    // Groups at home

    /// Who somebody at home is, by their account.
    fn person(&self, address: Address) -> Option<Uuid> {
        self.contacts.iter().find(|contact| contact.address == address)?.person
    }

    /// The group at this home whose chat it is, as the hub knows it.
    /// Who is in a chat before this device is in it, and which group at home it is for, as far as the hub knows. That can
    /// take long, such as for a child who needs permission first. It is only for people to see: what the chat is really
    /// like is in the chat.
    fn outline(&self, row: &ChatRow) -> Option<ChatState> {
        let hub = row.hub.as_ref().filter(|_| row.state.members.is_empty())?;
        let me = self.me();
        let member = |address: Address| {
            let contact = self.contacts.iter().find(|contact| contact.address == address);
            Member {
                address,
                name: contact.map_or("Someone", |contact| &contact.name).into(),
                home: contact.map(|contact| contact.home.clone()).unwrap_or_default(),
                identity: contact.and_then(|contact| contact.identity.clone()).unwrap_or_else(|| {
                    // The hub does not say it of somebody whose home isn't connected with this one.
                    PublicIdentity { signing: Bytes(Vec::new()), sealing: Bytes(Vec::new()) }
                }),
                role: if contact.is_some_and(Contact::is_ai) { MemberRole::Ai } else { MemberRole::Member },
                newer: More::new(),
            }
        };
        let group = self.groups.iter().flatten().find(|group| Circle::chat(group.id, me.home) == row.id);
        let is_of_two = hub.members.iter().any(|other| NewChat::id_of_two(me, other.address) == row.id);
        Some(ChatState {
            kind: if is_of_two { ChatKind::Direct } else { ChatKind::Group },
            title: group.and_then(|group| group.name.clone()).unwrap_or_default(),
            members: hub.members.iter().map(|one| member(one.address)).collect(),
            group: group.map(|group| HomeGroup {
                home: me.home,
                id: group.id,
                changed: group.changed,
                waiting: Vec::new(),
                newer: More::new(),
            }),
            ..row.state.clone()
        })
    }

    fn group_of(&self, row: &ChatRow) -> Option<&Circle> {
        let group = row.state.group.as_ref().filter(|group| group.home == self.me().home)?;
        self.groups.iter().flatten().find(|circle| circle.id == group.id)
    }

    /// Whether it is the chat of a group that this person is not in any more, or that somebody has deleted. If the group
    /// comes back, so does the chat.
    fn is_put_away(&self, chat: Uuid) -> bool {
        let Some(row) = self.rows.get(&chat).filter(|_| self.groups.is_some()) else { return false };
        let is_ours = row.state.group.as_ref().is_some_and(|group| group.home == self.me().home);
        is_ours && !row.state.is_ai(self.me()) && self.group_of(row).is_none()
    }

    /// Whether this device leaves it to somebody else for now to tell the chat what is new about its group.
    fn leaves_to_others(&self, group: &Circle) -> bool {
        let is_mine = group.changed_by == self.person(self.me());
        // Whoever left the group cannot tell its chat any more.
        let is_there = group.changed_by.is_some_and(|by| group.people.contains(&by));
        is_there && !is_mine && self.heard.get(&group.id).is_some_and(|heard| heard.elapsed() < THEIR_TURN)
    }

    /// The groups that a chat has to follow, with what it knows of them.
    fn untold(&self) -> impl Iterator<Item = (&HomeGroup, &Circle)> {
        let rows = self.rows.values().filter(|row| !row.gone);
        let groups = rows.filter_map(|row| Some((row.state.group.as_ref()?, self.group_of(row)?)));
        groups.filter(|(known, group)| known.changed != group.changed)
    }

    /// Whether a chat knows something newer about its group than this device has heard from the hub.
    pub fn is_behind_groups(&self) -> bool {
        self.untold().any(|(known, group)| known.changed > group.changed)
    }

    /// How long until this device tells a chat about its group, because nobody else did.
    pub fn until_my_turn(&self) -> Option<Duration> {
        let waits = self.untold().filter(|(_, group)| self.leaves_to_others(group));
        waits.filter_map(|(_, group)| Some(THEIR_TURN.saturating_sub(self.heard.get(&group.id)?.elapsed()))).min()
    }

    /// Groups that somebody made without an app, such as through the AI, and whose chat this person's apps start.
    pub fn groups_without_chat(&self) -> Vec<Circle> {
        let (home, me) = (self.me().home, self.person(self.me()));
        let mine = self.groups.iter().flatten().filter(|group| group.chat_by.is_some() && group.chat_by == me);
        mine.filter(|group| !self.rows.contains_key(&Circle::chat(group.id, home))).cloned().collect()
    }

    /// Has a chat take over what its group is called now and who is not in it any more. Whoever is new in the group only
    /// comes in if somebody in the chat lets them, so that the hub cannot put anybody in who listens.
    fn follow_group(&self, state: &mut ChatState, group: &Circle) {
        let me = self.me();
        let Some(known) = state.group.as_mut().filter(|known| known.changed != group.changed) else { return };
        if self.leaves_to_others(group) {
            return;
        }
        known.changed = group.changed;
        known.waiting.retain(|person| group.people.contains(person));
        state.title = group.name.clone().unwrap_or_default();
        state.members.retain(|member| {
            let is_other = member.role == MemberRole::Ai || member.address.home != me.home || member.address == me;
            is_other || self.person(member.address).is_none_or(|person| group.people.contains(&person))
        });
    }

    /// Lets people of this home into the chat of their group, or notes who is still waiting for an app with keys.
    fn bring(&self, state: &mut ChatState, people: &[Uuid]) -> Result<(), Error> {
        let home = self.me().home;
        for person in people {
            let is_them = |contact: &&Contact| contact.address.home == home && contact.person == Some(*person);
            let contact = self.contacts.iter().find(is_them).filter(|contact| contact.identity.is_some());
            let Some(known) = state.group.as_mut().filter(|group| group.home == home) else { return Ok(()) };
            match contact {
                Some(contact) => {
                    known.waiting.retain(|other| other != person);
                    if state.member(contact.address).is_none() {
                        // Everybody at home can change the group, so they can do the same here.
                        state.members.push(self.new_member(contact.address, MemberRole::Admin)?);
                    }
                }
                None if !known.waiting.contains(person) => known.waiting.push(*person),
                None => {}
            }
        }
        Ok(())
    }

    // Coming in

    pub fn is_in(&mut self, chat: Uuid) -> bool {
        self.device.is_in(chat)
    }

    fn row_mut(&mut self, chat: Uuid) -> Result<&mut ChatRow, Error> {
        self.rows.get_mut(&chat).ok_or(Error::NotInChat)
    }

    /// Goes through the door. The letter that says so still has to be sent.
    pub fn join(&mut self, chat: Uuid, door: &ChatDoor) -> Result<(), Error> {
        let Changed { data, change } = self.device.join(chat, &door.data, &door.key)?;
        let state = self.device.state(chat)?;
        if !state.is_what_its_id_says(chat, self.me(), &self.contacts, self.groups.as_deref().unwrap_or_default()) {
            self.device.forget(chat)?;
            return Err(Error::Forged("another chat in the place of this one"));
        }
        let row = self.row_mut(chat)?;
        row.state = state;
        row.leaving.clear();
        row.changing = None;
        row.renewed = Timestamp::now();
        row.joining = Some(NewLetter {
            id: Uuid::now_v7(),
            epoch: door.epoch,
            data: data.into(),
            change: Some(change),
            copy: None,
            again: None,
            unread: false,
            more: More::new(),
        });
        self.save(&[chat], |_| Ok(()))
    }

    pub fn joined(&mut self, chat: Uuid, posted: Posted) -> Result<(), Error> {
        let row = self.row_mut(chat)?;
        row.joining = None;
        row.cursor = posted.number;
        if let Some(hub) = &mut row.hub {
            hub.last = hub.last.max(posted.number);
        }
        self.begin_epoch(chat, posted.number)?;
        self.save(&[chat], |_| Ok(()))
    }

    /// The group is as it is now since this letter.
    fn begin_epoch(&mut self, chat: Uuid, number: i64) -> Result<(), Error> {
        let epoch = number as u64;
        self.row_mut(chat)?.epoch = epoch;
        self.device.set_epoch(chat, epoch);
        Ok(())
    }

    /// Whether the hub of this home still has to hear from the one that keeps the chat what this device knows already.
    /// That is so after the hub of this home went back to a backup, and it asks right away.
    pub fn is_behind(&self, chat: Uuid) -> bool {
        let is_behind = |row: &ChatRow| {
            let is_copy = row.hub.as_ref().is_some_and(|hub| hub.keeper != self.me().home && hub.last < row.cursor);
            is_copy && !row.went_back
        };
        self.rows.get(&chat).is_some_and(is_behind)
    }

    /// Whether the group is the one that the hub knows. Only sure to be so once every letter up to `last` is read. If it
    /// is not, the hub has lost changes that this device knows of, and others have gone on without them.
    pub fn is_in_step(&self, chat: Uuid) -> bool {
        self.rows
            .get(&chat)
            .is_none_or(|row| row.hub.as_ref().is_none_or(|hub| row.cursor != hub.last || row.epoch == hub.epoch))
    }

    /// The hub and this device do not agree on what happened in a chat, so this device comes in anew. What it knows
    /// about the chat counts if it is newer than what the hub knows.
    pub fn lose_track(&mut self, chat: Uuid) -> Result<(), Error> {
        let row = self.row_mut(chat)?;
        if row.lost.as_ref().is_none_or(|lost| lost.changed < row.state.changed) {
            row.lost = Some(row.state.clone());
        }
        self.forget(chat)
    }

    /// Starts over with a chat. What was said stays.
    pub fn forget(&mut self, chat: Uuid) -> Result<(), Error> {
        self.device.forget(chat)?;
        for job in self.jobs.values_mut().filter(|job| job.chat == chat) {
            job.sealed = None;
        }
        let row = self.row_mut(chat)?;
        row.joining = None;
        row.changing = None;
        row.start = None;
        row.went_back = false;
        self.save(&[chat], |_| Ok(()))
    }

    pub fn started(&mut self, chat: Uuid) -> Result<(), Error> {
        let row = self.row_mut(chat)?;
        (row.start, row.needs_permission) = (None, false);
        self.save(&[chat], |_| Ok(()))
    }

    /// The hub did not take a new chat, and maybe because this person needs permission for it.
    pub fn not_started(&mut self, chat: Uuid, needs_permission: bool) -> Result<(), Error> {
        let row = self.row_mut(chat)?;
        if std::mem::replace(&mut row.needs_permission, needs_permission) == needs_permission {
            return Ok(());
        }
        self.save(&[chat], |_| Ok(()))
    }

    // Letters

    /// Deals with letters that follow each other and returns whose they were. Fails with [`Error::StartOver`] if this device lost track.
    pub fn take(&mut self, chat: Uuid, letters: Vec<Letter>) -> Result<Vec<Address>, Error> {
        let mut new = Vec::new();
        let mut settled = Vec::new();
        let mut result = Ok(());
        for letter in letters {
            let (id, number, at) = (letter.id, letter.number, letter.at);
            match self.take_one(chat, letter, &mut settled) {
                Ok(item) => new.extend(item),
                Err(error) => {
                    if let Error::NotAllowed { by, changed, .. } = error {
                        let row = self.row_mut(chat)?;
                        row.refused = Some(changed);
                        let name = row.state.member(by).map(|member| member.name.clone()).unwrap_or_default();
                        let what = What::Happened(vec![Event::NotAllowed { who: by, name }]);
                        new.push(Item { chat, letter: id, number, at, from: by, what, exact: None, again: false });
                    }
                    tracing::warn!("Lost track of chat {chat} at letter {number}: {error}");
                    result = Err(Error::StartOver);
                    break;
                }
            }
            self.row_mut(chat)?.cursor = number;
        }
        self.save(&[chat], |changes| {
            for item in &new {
                changes.add_item(item, item.what == What::Unreadable)?;
            }
            settled.iter().try_for_each(|job| changes.remove_job(*job))
        })?;
        let senders = new.iter().map(|item| item.from).collect();
        for item in new {
            self.remember(item);
        }
        result.map(|()| senders)
    }

    fn take_one(&mut self, chat: Uuid, letter: Letter, settled: &mut Vec<u64>) -> Result<Option<Item>, Error> {
        // Away for so long that the letters in between are gone, or the hub went back to a backup and has lost some that
        // this device knows. What was said in them is in the archive.
        let cursor = self.row_mut(chat)?.cursor;
        if letter.number <= cursor || letter.previous.is_some_and(|previous| previous != cursor) {
            return Err(Error::Forged("a letter out of order"));
        }
        let (id, Spot { number, at }, again) = (letter.id, letter.spot(), letter.again.is_some());
        let item = |from, what| Item { chat, letter: id, number, at, from, what, exact: None, again };
        let me = self.me();

        if letter.device == self.device.certificate.device {
            if self.row_mut(chat)?.changing.take_if(|change| change.id == letter.id).is_some() {
                let before = self.device.state(chat)?;
                self.device.confirm(chat)?;
                self.begin_epoch(chat, letter.number)?;
                return Ok(self.changed(chat, me, &before)?.map(|events| item(me, events)));
            }
            let job = self.jobs.iter().find(|(_, job)| job.id == letter.id).map(|(number, _)| *number);
            let job = job.and_then(|number| {
                settled.push(number);
                self.jobs.remove(&number)
            });
            return Ok(job.and_then(|job| match job.task {
                Task::Say(content) if job.again.is_none() => Some(item(me, What::Said(content))),
                _ => None,
            }));
        }

        if letter.kind == LetterKind::Change {
            if self.row_mut(chat)?.changing.take().is_some() {
                self.device.discard(chat)?;
            }
            let leaving = self.row_mut(chat)?.leaving.clone();
            return match self.device.open(chat, letter.data.as_ref(), &leaving)? {
                Opened::Changed { by, before } => {
                    self.begin_epoch(chat, letter.number)?;
                    Ok(self.changed(chat, by, &before)?.map(|events| item(by, events)))
                }
                Opened::Removed => Ok(None),
                Opened::Message { .. } => Err(Error::Forged("a message in the clothes of a change")),
            };
        }

        if self.has(chat, letter.id) {
            // From the archive, where another device of this person was faster. The keys still have to move on,
            // and whoever wants to go still has to be let go.
            if let Ok(Opened::Message { from, data, .. }) = self.device.open(chat, letter.data.as_ref(), &[])
                && serde_json::from_slice(&data).is_ok_and(|content: Content| content == Content::Leave)
            {
                self.row_mut(chat)?.leaving.push(from);
            }
            return Ok(None);
        }
        match self.device.open(chat, letter.data.as_ref(), &[]) {
            Ok(Opened::Message { from, device, data }) if device == letter.device => {
                let (content, exact) = Content::read(&data);
                if content == Content::Leave {
                    self.row_mut(chat)?.leaving.push(from);
                }
                Ok(Some(Item { exact, ..item(from, What::Said(content)) }))
            }
            Ok(Opened::Message { .. }) => Err(Error::Forged("a letter with the wrong sender")),
            Ok(_) => Err(Error::Forged("a change in the clothes of a message")),
            Err(error) => {
                tracing::warn!("Letter {} of chat {chat} does not open: {error}", letter.number);
                Ok(Some(item(me, What::Unreadable)))
            }
        }
    }

    /// Takes over the new state of the group and says what is different.
    fn changed(&mut self, chat: Uuid, by: Address, before: &ChatState) -> Result<Option<What>, Error> {
        let after = self.device.state(chat)?;
        let homes = after.homes();
        let mut events = Vec::new();
        for member in &before.members {
            match after.member(member.address) {
                None if member.role == MemberRole::Ai => {
                    let left = !homes.contains(&member.address.home);
                    events.push(Event::AiWent { ai: Some(member.into()), left });
                }
                None => events.push(Event::Removed { who: member.address, name: member.name.clone() }),
                Some(now) if now.identity != member.identity => {
                    events.push(Event::NewKeys { who: member.address, name: member.name.clone() });
                }
                Some(_) => {}
            }
        }
        for member in after.members.iter().filter(|member| before.member(member.address).is_none()) {
            events.push(match member.role {
                MemberRole::Ai => {
                    let asked = before.asked_for(member.address.home).is_some();
                    Event::AiCame { ai: Some(member.into()), asked }
                }
                _ => Event::Added { who: member.address, name: member.name.clone() },
            });
        }
        let name = |home| after.members.iter().find(|it| it.address.home == home).map(|it| it.home.clone());
        for asked in after.asked.iter().filter(|asked| before.asked_for(asked.home).is_none()) {
            let home = asked.home;
            events.push(Event::AiAsked { home, name: name(home).unwrap_or_default() });
        }
        for asked in &before.asked {
            let (home, withdrawn) = (asked.home, asked.agreed.contains(&by.home));
            // Without its home there is nobody left to ask.
            if after.asked_for(home).is_none()
                && after.ai_of(home).is_none()
                && let Some(name) = name(home)
            {
                events.push(Event::AiDeclined { home, name, withdrawn });
            }
        }
        if before.title != after.title {
            events.push(Event::Renamed { title: after.title.clone() });
        }
        if before.emblem() != after.emblem() {
            events.push(match after.emblem() {
                Emblem::Members => Event::PictureRemoved,
                Emblem::Emoji(_) | Emblem::Photo(_) => Event::PictureChanged,
            });
        }
        let is_replaced = |photo: &&Photo| photo.from == self.me() && after.photo.as_ref() != Some(photo);
        self.replaced.extend(before.photo.as_ref().filter(is_replaced).map(|photo| (chat, photo.id)));
        let link = |state: &ChatState| state.link.as_ref().map(|link| link.link.clone());
        if link(before) != link(&after) {
            events.push(if after.link.is_some() { Event::LinkCreated } else { Event::LinkTurnedOff });
        }
        let is_me = by == self.me();
        let row = self.row_mut(chat)?;
        row.leaving.retain(|address| after.member(*address).is_some());
        row.state = after;
        if is_me {
            row.renewed = Timestamp::now();
        }
        Ok((!events.is_empty()).then_some(What::Happened(events)))
    }

    // Changing a chat

    /// Prepares a change of the group. It waits in [`ChatRow::changing`].
    fn change(&mut self, chat: Uuid, state: &ChatState) -> Result<(), Error> {
        let (hub, before) = (self.row_mut(chat)?.hub.clone(), self.row_mut(chat)?.state.clone());
        let mut state = state.clone();
        if state != before && state.changed <= before.changed {
            // Somebody may say that the last time was at the end of all days.
            let after = before.changed.checked_add(SignedDuration::from_micros(1)).unwrap_or(before.changed);
            state.changed = Timestamp::now().max(after);
        }
        let is_in_use = |address, device| hub.as_ref().is_none_or(|hub| !is_signed_out(hub, address, device));
        let epoch = self.device.epoch(chat)?;
        let Changed { data, change } = self.device.prepare(chat, &state, is_in_use)?;
        self.row_mut(chat)?.changing = Some(NewLetter {
            id: Uuid::now_v7(),
            epoch,
            data: data.into(),
            change: Some(change),
            copy: None,
            again: None,
            unread: false,
            more: More::new(),
        });
        self.save(&[chat], |_| Ok(()))
    }

    pub fn discard_change(&mut self, chat: Uuid) -> Result<(), Error> {
        if self.row_mut(chat)?.changing.take().is_some() {
            self.device.discard(chat)?;
            self.save(&[chat], |_| Ok(()))?;
        }
        Ok(())
    }

    /// The hub will never take the change that is waiting.
    pub fn give_up_change(&mut self, chat: Uuid) -> Result<(), Error> {
        self.row_mut(chat)?.lost = None;
        self.discard_change(chat)
    }

    /// Prepares whatever keeps the chat in order: devices that were signed out leave, people with new keys get them,
    /// and old keys are replaced. Returns whether there is something to send.
    pub fn tidy(&mut self, chat: Uuid) -> Result<bool, Error> {
        let me = self.me();
        let Some(row) = self.rows.get(&chat) else { return Ok(false) };
        let Some(hub) = row.hub.clone().filter(|hub| hub.last == row.cursor) else { return Ok(false) };
        let mut state = row.state.clone();
        if state.member(me).is_none_or(|member| member.role == MemberRole::Ai) {
            // The AI keeps out of what happens to a chat. It only renews its own keys.
            return Ok(false);
        }
        if let Some(lost) = row.lost.clone() {
            // The hub lost it, or somebody changed it who may not, and nobody has done anything to the chat since.
            let is_due = lost.changed > state.changed || row.refused == Some(state.changed);
            let is_other = lost != ChatState { changed: lost.changed, ..state.clone() };
            if is_due && is_other && state.may_become(&lost, me, &row.leaving).is_ok() {
                self.change(chat, &lost)?;
                return Ok(true);
            }
            let row = self.row_mut(chat)?;
            (row.lost, row.refused) = (None, None);
            self.save(&[chat], |_| Ok(()))?;
        }
        let row = self.rows.get(&chat).ok_or(Error::NotInChat)?;
        state.members.retain(|member| member.address == me || !row.leaving.contains(&member.address));
        if let Some(group) = self.group_of(row) {
            self.follow_group(&mut state, group);
        }
        let waiting = state.group.as_ref().map(|group| group.waiting.clone()).unwrap_or_default();
        self.bring(&mut state, &waiting)?;
        let heir = state.heir().filter(|_| state.has_known_rules());
        for member in state.members.iter_mut().filter(|member| Some(member.address) == heir) {
            member.role = MemberRole::Admin;
        }
        // Somebody whose home was not connected for a while. The hub puts them back in with the next change.
        let mut is_back = false;
        for member in &mut state.members {
            let contact = self.contacts.iter().find(|contact| contact.address == member.address);
            let is_missing = hub.members.iter().all(|known| known.address != member.address);
            is_back |= is_missing && hub.keeper == me.home && contact.is_some_and(|it| it.identity.is_some());
            if let Some(identity) = contact.and_then(|contact| contact.identity.as_ref()) {
                member.identity = identity.clone();
            }
            // Other homes only know from here what the AI of this one is called.
            if let Some(ai) = contact.filter(|contact| contact.is_ai()) {
                member.name.clone_from(&ai.name);
            }
        }
        state.settle();
        let used =
            self.items.get(&chat).and_then(|items| items.values().last()).is_some_and(|item| item.at > row.renewed);
        let is_old = used && row.renewed + RENEW_AFTER < Timestamp::now();
        let has_new_state = state != row.state;
        let has_strangers = self.device.devices(chat)?.iter().any(|(address, device)| {
            is_signed_out(&hub, *address, *device) && *device != self.device.certificate.device
        });
        if has_new_state || is_back || has_strangers || is_old || self.device.has_old_self(chat)? {
            self.change(chat, &state)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Tries to make a wish come true. Returns whether there is something to send for it.
    pub fn grant(&mut self, chat: Uuid, wish: &Wish) -> Result<bool, Error> {
        let before = self.rows.get(&chat).ok_or(Error::NotInChat)?.state.clone();
        let mut after = before.clone();
        // Anybody can do these, whatever else is allowed there.
        let is_always_fine = matches!(wish, Wish::NewKey(_) | Wish::Ai { on: false, .. });
        if !is_always_fine && !before.has_known_rules() {
            return Err(Error::OtherRules);
        }
        match wish {
            Wish::Rename(title) => after.title = title.trim().chars().take(80).collect(),
            Wish::Show(emblem) => after.show(emblem.clone()),
            Wish::Add(people) => {
                for who in people {
                    let member = self.new_member(*who, MemberRole::Member)?;
                    if after.member(member.address).is_none() {
                        after.members.push(member);
                    }
                }
            }
            Wish::Bring(people) => self.bring(&mut after, people)?,
            Wish::Remove(address) => after.members.retain(|member| member.address != *address),
            Wish::MakeAdmin(address) => {
                for member in after.members.iter_mut().filter(|member| member.address == *address) {
                    member.role = MemberRole::Admin;
                }
            }
            Wish::Ai { home, on: true } => {
                let me = self.me();
                let ai = match *home == me.home {
                    true => {
                        let ai = self.contacts.iter().find(|contact| contact.is_ai()).ok_or(Error::NoSuchContact)?;
                        Some(self.new_member(ai.address, MemberRole::Ai)?)
                    }
                    false => None,
                };
                after.agree_to_ai(*home, me, ai);
            }
            Wish::Ai { home, on: false } => after.send_ai_away(*home),
            Wish::Link(link) => after.link.clone_from(link),
            Wish::NewKey(changes) if self.device.changes(chat)? == *changes => {
                self.change(chat, &before)?;
                return Ok(true);
            }
            Wish::NewKey(_) => {}
        }
        after.settle();
        if before == after {
            return Ok(false);
        }
        before.may_become(&after, self.me(), &[])?;
        self.change(chat, &after)?;
        Ok(true)
    }

    fn new_member(&self, address: Address, role: MemberRole) -> Result<Member, Error> {
        let contact = self.contacts.iter().find(|contact| contact.address == address).ok_or(Error::NoSuchContact)?;
        Ok(Member {
            address,
            name: contact.name.clone(),
            home: contact.home.clone(),
            identity: contact.identity.clone().ok_or(Error::NotReachable)?,
            role: if contact.is_ai() { MemberRole::Ai } else { role },
            newer: More::new(),
        })
    }

    // What a person does

    /// Starts a chat, or finds the one there already is for two people.
    pub fn start(
        &mut self,
        kind: ChatKind,
        title: &str,
        emoji: &str,
        others: &[Address],
        with_ai: bool,
    ) -> Result<Uuid, Error> {
        let me = self.me();
        let (keeper, seed) = match (kind, others) {
            (ChatKind::Direct, [other]) => NewChat::seed_of_two(me, *other),
            (ChatKind::Direct, _) => return Err(Error::NoSuchContact),
            (ChatKind::Group, _) => (me.home, random_bytes::<16>().to_vec()),
        };
        // In a chat of two, both can do the same.
        let role = if kind == ChatKind::Direct { MemberRole::Admin } else { MemberRole::Member };
        let mut state = self.new_state(kind, title, emoji)?;
        self.let_in(&mut state, others, role, with_ai)?;
        self.begin(keeper, seed, state)
    }

    /// Starts the chat of a group at home, or finds the one it has. `guests` are people of other homes. If only two people
    /// were chosen for something, it is the chat that they have anyway.
    pub fn start_group(
        &mut self,
        group: &Circle,
        emoji: &str,
        guests: &[Address],
        with_ai: bool,
    ) -> Result<Uuid, Error> {
        let me = self.me();
        let mine = self.person(me);
        let others: Vec<Uuid> = group.people.iter().copied().filter(|person| Some(*person) != mine).collect();
        if let (None, [other], []) = (&group.name, others.as_slice(), guests) {
            let other = self.contacts.iter().find(|it| it.address.home == me.home && it.person == Some(*other));
            let other = other.ok_or(Error::NoSuchContact)?.address;
            return self.start(ChatKind::Direct, "", "", &[other], with_ai);
        }
        let mut state = self.new_state(ChatKind::Group, group.name.as_deref().unwrap_or_default(), emoji)?;
        let (home, id, changed) = (me.home, group.id, group.changed);
        state.group = Some(HomeGroup { home, id, changed, waiting: Vec::new(), newer: More::new() });
        self.bring(&mut state, &others)?;
        self.let_in(&mut state, guests, MemberRole::Member, with_ai)?;
        self.begin(home, Circle::chat_seed(id), state)
    }

    fn new_state(&self, kind: ChatKind, title: &str, emoji: &str) -> Result<ChatState, Error> {
        Ok(ChatState {
            kind,
            title: title.trim().into(),
            emoji: emoji.into(),
            photo: None,
            members: vec![self.new_member(self.me(), MemberRole::Admin)?],
            asked: Vec::new(),
            link: None,
            group: None,
            changed: Timestamp::now(),
            needs: Vec::new(),
            newer: More::new(),
        })
    }

    fn let_in(&self, state: &mut ChatState, who: &[Address], role: MemberRole, with_ai: bool) -> Result<(), Error> {
        for who in who {
            if state.member(*who).is_none() {
                state.members.push(self.new_member(*who, role)?);
            }
        }
        if with_ai && let Some(ai) = self.contacts.iter().find(|contact| contact.is_ai() && contact.identity.is_some())
        {
            state.members.push(self.new_member(ai.address, MemberRole::Ai)?);
        }
        Ok(())
    }

    fn begin(&mut self, keeper: HubKey, seed: Vec<u8>, state: ChatState) -> Result<Uuid, Error> {
        let id = NewChat::id_of(keeper, &seed);
        if self.rows.get(&id).is_some_and(|row| !row.gone) {
            return Ok(id);
        }
        self.device.forget(id)?;
        let change = self.device.create(id, &state)?;
        let row = ChatRow {
            id,
            cursor: 0,
            epoch: 0,
            era: None,
            went_back: false,
            lost: None,
            hub: None,
            gone: false,
            leaving: Vec::new(),
            start: Some(NewChat { id, keeper, seed: seed.into(), change }),
            needs_permission: false,
            joining: None,
            changing: None,
            refused: None,
            renewed: state.changed,
            since: state.changed,
            read: 0,
            state,
        };
        self.rows.insert(id, row);
        self.save(&[id], |_| Ok(()))?;
        Ok(id)
    }

    /// Puts something on the list of what has to be sent.
    pub fn add_job(&mut self, chat: Uuid, task: Task) -> Result<Uuid, Error> {
        self.add_job_as(Uuid::now_v7(), chat, task)
    }

    pub fn add_job_as(&mut self, id: Uuid, chat: Uuid, task: Task) -> Result<Uuid, Error> {
        if self.rows.get(&chat).is_none_or(|row| row.gone) {
            return Err(Error::NotInChat);
        }
        let number = self.next_job_number();
        let job = Job { id, chat, at: Timestamp::now(), task, sealed: None, failed: false, again: None };
        self.save(&[chat], |changes| changes.set_job(number, &job))?;
        self.jobs.insert(number, job);
        Ok(id)
    }

    /// Removes a message that could not be sent, or tries it again.
    pub fn deal_with_failed(&mut self, id: Uuid, again: bool) -> Result<(), Error> {
        let Some((&number, job)) = self.jobs.iter_mut().find(|(_, job)| job.id == id && job.failed) else {
            return Ok(());
        };
        let chat = job.chat;
        job.failed = false;
        let job = job.clone();
        if !again {
            self.jobs.remove(&number);
        }
        self.save(&[chat], |changes| if again { changes.set_job(number, &job) } else { changes.remove_job(number) })
    }

    pub fn see(&mut self, chat: Uuid, number: i64) -> Result<bool, Error> {
        let me = self.me();
        let row = self.row_mut(chat)?;
        let seen = row.hub.as_ref().and_then(|hub| hub.members.iter().find(|member| member.address == me));
        if number <= row.read.max(seen.map_or(0, |member| member.read)) {
            return Ok(false);
        }
        row.read = number;
        self.stale.insert(chat);
        Ok(true)
    }

    /// How far the person has read where the hub does not know it yet. Not where something that this device says is
    /// still on its way.
    pub fn untold_reads(&self) -> Vec<(Uuid, i64)> {
        let me = self.me();
        let waits = |chat: Uuid| self.jobs.values().any(|job| job.chat == chat && !job.failed);
        let rows = self.rows.values().filter(|row| !row.gone && !waits(row.id));
        let new = rows.filter(|row| {
            let hub = row.hub.iter().flat_map(|hub| &hub.members).find(|member| member.address == me);
            hub.is_some_and(|member| member.read < row.read)
        });
        new.map(|row| (row.id, row.read)).collect()
    }

    /// The hub hears of it afterwards. Nothing happens in a chat that it does not know yet.
    pub fn set_options(&mut self, chat: Uuid, options: ChatOptions) -> Result<bool, Error> {
        let row = self.row_mut(chat)?;
        match row.hub.as_mut().filter(|hub| hub.options != options) {
            Some(hub) => hub.options = options,
            None => return Ok(false),
        }
        self.save(&[chat], |_| Ok(()))?;
        Ok(true)
    }

    // Sending

    /// The oldest first, and that is what has to go out again.
    pub fn next_job(&self, skip: &HashSet<Uuid>) -> Option<(u64, Job)> {
        self.jobs
            .iter()
            .filter(|(_, job)| !job.failed && !skip.contains(&job.chat))
            .min_by_key(|(number, job)| (job.again.is_none(), **number))
            .map(|(number, job)| (*number, job.clone()))
    }

    /// Seals a message, and a copy for each person.
    ///
    /// Only the devices that are in the chat now can open the message itself. When they are switched off, broken or lost,
    /// a new device of the same person reads the copy. The hub drops it as soon as one of their devices has put the
    /// message into the archive, which is sealed for the same person.
    pub fn seal(&mut self, number: u64) -> Result<NewLetter, Error> {
        let job = self.jobs.get(&number).ok_or(Error::NotInChat)?.clone();
        if let Some(sealed) = job.sealed {
            return Ok(sealed);
        }
        let Task::Say(content) = &job.task else { return Err(Error::Forged("a change as a message")) };
        let content = serde_json::to_vec(content).expect("plain data");
        let row = self.rows.get(&job.chat).ok_or(Error::NotInChat)?;
        let me = self.me();
        let has_device = |address: Address| {
            let hub = row.hub.as_ref();
            hub.and_then(|hub| hub.members.iter().find(|member| member.address == address))
                .is_some_and(|member| !member.devices.is_empty())
        };
        let needs_copy =
            |member: &&Member| member.address != me && (member.role != MemberRole::Ai || !has_device(member.address));
        let others: Vec<&Member> = row.state.members.iter().filter(needs_copy).collect();
        let copy = if others.is_empty() {
            None
        } else {
            let copy = SignedCopy {
                certificate: self.device.certificate.clone(),
                device_key: self.device.public_key().to_vec().into(),
                signature: self.device.sign(&copy_message(job.chat, job.id, &content))?.into(),
                content: content.clone().into(),
            };
            let copy = serde_json::to_vec(&copy).expect("plain data");
            Some(envelope::seal(self.device.provider.crypto(), Purpose::Copy, job.chat, others, &copy)?)
        };
        let epoch = self.device.epoch(job.chat)?;
        let data = self.device.seal(job.chat, &content)?.into();
        // It says something about a chat days later, too, while somebody writes the next thing.
        let unread = row.state.is_ai(me);
        let sealed =
            NewLetter { id: job.id, epoch, data, change: None, copy, again: job.again, unread, more: More::new() };
        let job = Job { sealed: Some(sealed.clone()), ..job };
        self.save(&[], |changes| changes.set_job(number, &job))?;
        self.jobs.insert(number, job);
        Ok(sealed)
    }

    /// The chat has changed, so it has to be sealed again.
    pub fn unseal(&mut self, number: u64) {
        if let Some(job) = self.jobs.get_mut(&number) {
            job.sealed = None;
        }
    }

    pub fn sent(&mut self, number: u64, posted: Posted) -> Result<(), Error> {
        let Some(job) = self.jobs.remove(&number) else { return Ok(()) };
        let me = self.me();
        if job.again.is_some() {
            // It stays where it was in the chat.
            return self.save(&[job.chat], |changes| changes.remove_job(number));
        }
        let Task::Say(content) = job.task else { return Ok(()) };
        let item = Item {
            chat: job.chat,
            letter: job.id,
            number: posted.number,
            at: posted.at,
            from: me,
            what: What::Said(content),
            exact: None,
            again: false,
        };
        self.save(&[job.chat], |changes| {
            changes.add_item(&item, false)?;
            changes.remove_job(number)
        })?;
        self.remember(item);
        Ok(())
    }

    pub fn finish_job(&mut self, number: u64) -> Result<(), Error> {
        let Some(job) = self.jobs.remove(&number) else { return Ok(()) };
        self.save(&[job.chat], |changes| changes.remove_job(number))
    }

    pub fn fail_job(&mut self, number: u64) -> Result<(), Error> {
        let Some(job) = self.jobs.get_mut(&number) else { return Ok(()) };
        if job.again.is_some() {
            // Nobody would know what to do about it.
            return self.finish_job(number);
        }
        job.failed = true;
        job.sealed = None;
        let job = job.clone();
        self.save(&[job.chat], |changes| changes.set_job(number, &job))
    }

    // The archive

    pub fn to_archive(&self, most: usize) -> Result<Vec<Item>, Error> {
        self.store.not_archived(most)
    }

    pub fn seal_for_archive(&self, item: &Item) -> Archived {
        let data = serde_json::to_vec(item).expect("plain data");
        Archived {
            chat: item.chat,
            letter: item.letter,
            number: item.number,
            at: item.at,
            data: self.archive_key.seal(&archive_place(item.chat, item.letter), &data).into(),
            key: None,
        }
    }

    pub fn archived(&mut self, items: &[Item]) -> Result<(), Error> {
        self.save(&[], |changes| items.iter().try_for_each(|item| changes.archived(item)))
    }

    /// Takes over what other devices of this person knew, and copies of messages that came while there was none. Answers
    /// whether there are chats again that have to be brought to the hub.
    pub fn read_archive(&mut self, page: ArchivePage) -> Result<bool, Error> {
        let is_revived = match &page.era {
            Some(era) if self.era != Some(era.id) => self.begin_era(era)?,
            _ => false,
        };
        let mut new = Vec::new();
        for archived in page.items.iter().filter(|archived| !self.has(archived.chat, archived.letter)) {
            match self.open_archived(archived) {
                Ok(item) => new.push((item, archived.key.is_none())),
                Err(error) => tracing::warn!("Something in the archive does not open: {error}"),
            }
        }
        self.archive_after = page.next;
        let chats: Vec<Uuid> = new.iter().map(|(item, _)| item.chat).collect();
        self.save(&chats, |changes| {
            new.iter().try_for_each(|(item, archived)| changes.add_item(item, *archived))?;
            changes.set_single("archive_after", &page.next)
        })?;
        for (item, _) in new {
            self.remember(item);
        }
        Ok(is_revived)
    }

    /// The hub of this home was restored from a backup, unless this device has never asked it before. What the hub has
    /// lost since then comes back from here: the archive, and chats that began after the backup was made.
    fn begin_era(&mut self, era: &Era) -> Result<bool, Error> {
        let known = self.era.replace(era.id);
        let Some(since) = known.and_then(|known| era.lost_since(known)) else {
            self.save(&[], |changes| changes.set_single("era", &era.id))?;
            return Ok(false);
        };
        // The clocks of computers can be hours off. Should the hub know the chat after all, it says so.
        let since = since.checked_sub(SignedDuration::from_hours(24)).unwrap_or(Timestamp::MIN);
        let me = self.me();
        let is_lost = |row: &&ChatRow| row.gone && row.since >= since && row.state.member(me).is_some();
        let lost: Vec<(Uuid, ChatState, HubKey, Bytes)> = self
            .rows
            .values()
            .filter(is_lost)
            .filter_map(|row| {
                let hub = row.hub.as_ref().filter(|hub| hub.keeper == me.home)?;
                Some((row.id, row.state.clone(), hub.keeper, hub.seed.clone()?))
            })
            .collect();
        for (id, state, keeper, seed) in &lost {
            self.device.forget(*id)?;
            let change = self.device.create(*id, state)?;
            let row = self.row_mut(*id)?;
            row.start = Some(NewChat { id: *id, keeper: *keeper, seed: seed.clone(), change });
            (row.gone, row.cursor, row.epoch) = (false, 0, 0);
            row.leaving.clear();
        }
        let chats: Vec<Uuid> = lost.iter().map(|(id, ..)| *id).collect();
        // The hub takes only what it does not have, so everything can go there once more.
        let items = self.items.values().flat_map(BTreeMap::values).filter(|item| item.what != What::Unreadable);
        let items: Vec<Item> = items.cloned().collect();
        self.save(&chats, |changes| {
            items.iter().try_for_each(|item| changes.not_archived(item))?;
            changes.set_single("era", &era.id)
        })?;
        Ok(!chats.is_empty())
    }

    fn open_archived(&self, archived: &Archived) -> Result<Item, Error> {
        let Archived { chat, letter, number, at, data, key } = archived;
        let Some(key) = key else {
            let data = self
                .archive_key
                .open(&archive_place(*chat, *letter), data.as_ref())
                .map_err(|_| Error::Forged("an archive with another key"))?;
            let item: Item =
                serde_json::from_slice(&data).map_err(|_| Error::Forged("an archive that makes no sense"))?;
            return Ok(item.read_again());
        };
        let crypto = self.device.provider.crypto();
        let copy = envelope::open(crypto, Purpose::Copy, *chat, &self.device.identity, data, key)?;
        let copy: SignedCopy =
            serde_json::from_slice(&copy).map_err(|_| Error::Forged("a copy that makes no sense"))?;
        let from = copy.certificate.address;
        let member = self.rows.get(chat).and_then(|row| row.state.member(from)).map(|member| &member.identity);
        let contact = self.contacts.iter().find(|contact| contact.address == from);
        let identity = member
            .or(contact.and_then(|contact| contact.identity.as_ref()))
            .ok_or(Error::Forged("a copy from a stranger"))?;
        let message = copy_message(*chat, *letter, copy.content.as_ref());
        let key = copy.device_key.as_ref();
        if !is_signed_by(crypto, identity, &copy.certificate, key, &message, copy.signature.as_ref()) {
            return Err(Error::Forged("a copy with a wrong signature"));
        }
        let (content, exact) = Content::read(copy.content.as_ref());
        let what = What::Said(content);
        Ok(Item { chat: *chat, letter: *letter, number: *number, at: *at, from, what, exact, again: false })
    }
}

fn archive_place(chat: Uuid, letter: Uuid) -> Vec<u8> {
    [chat.as_bytes().as_slice(), letter.as_bytes()].concat()
}

/// Whether the hub knows somebody, but does not know this device of theirs any more.
fn is_signed_out(hub: &Chat, address: Address, device: Uuid) -> bool {
    hub.members.iter().any(|member| member.address == address && !member.devices.contains(&device))
}

#[cfg(test)]
mod tests;
