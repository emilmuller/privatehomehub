//! Sharing where somebody is, with the people in a chat and for a while.
//!
//! That somebody shares, until when and with whom are letters like any other. The positions are not, because letters
//! stay in the archive for good, and nobody needs a record of where they have been. They are sealed with a key that
//! came with the letter, signed by the device that shares, and the hub only has the newest one of each share.
//!
//! The key goes to the people who were in the chat, each on their own. So somebody who joins later does not get it, and
//! whoever leaves gets no positions that follow, because there is a new key before the next one.
//!
//! The AI of the home gets each position in an envelope of its own, whether it is in the chat or not, together with who
//! may see it. So it can help exactly those people. Everybody in the chat sees that it knows, and the person who shares
//! can leave it out at any time.

use std::collections::{BTreeMap, HashMap};

use hub_crypto::locker::Locker;
use hub_protocol::{
    Bytes,
    chats::{NewPosition, Sealed, SealedPosition},
};
use jiff::Timestamp;
use openmls_traits::crypto::OpenMlsCrypto;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    Error,
    content::Content,
    envelope::{self, Purpose},
    group::{Device, SUITE},
    identity::{Address, Identity},
    state::Member,
};

/// Positions are filled up to a multiple of this, so that their length says nothing.
const PADDING: usize = 256;

/// Where somebody is, at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub latitude: f64,
    pub longitude: f64,
    /// How far away from there they may be, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy: Option<f64>,
    /// Where they are going, in degrees from north over east.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<f64>,
    /// In metres a second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    pub at: Timestamp,
}

impl Position {
    fn is_on_earth(&self) -> bool {
        (-90.0..=90.0).contains(&self.latitude) && (-180.0..=180.0).contains(&self.longitude)
    }
}

/// What the others need to follow somebody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// `None` until they stop it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// The device that says where it is.
    pub device: Uuid,
    /// Its public key. All positions are signed with the other half.
    pub signer: Bytes,
    /// The key to the positions, for each of those who may see them.
    pub key: Sealed,
    /// Whether the AI of the home gets the positions too.
    pub with_ai: bool,
}

/// What the AI of the home gets to know, once for every position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForAi {
    share: Uuid,
    pub position: Position,
    pub until: Option<Timestamp>,
    /// The accounts that can see it as well.
    pub seen_by: Vec<Uuid>,
}

/// A share as it is now, after everything that was said about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sharing {
    pub id: Uuid,
    pub chat: Uuid,
    pub from: Address,
    pub device: Uuid,
    /// Whether this very device says where it is.
    pub is_from_here: bool,
    pub since: Timestamp,
    /// `None` until they stop it.
    pub until: Option<Timestamp>,
    /// Before its time was up, or because this person or whoever looks is not in the chat any more.
    pub stopped: bool,
    /// The accounts that can see the positions.
    pub seen_by: Vec<Uuid>,
    /// Whether whoever looks is one of them.
    pub can_see: bool,
    /// Whether the AI of the home knows it too, to help those who can see it.
    pub with_ai: bool,
}

impl Sharing {
    pub fn is_over(&self, now: Timestamp) -> bool {
        self.stopped || self.until.is_some_and(|until| until <= now)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Known {
    pub sharing: Sharing,
    signer: Bytes,
    key: Sealed,
}

/// Everything that was ever shared in a chat.
pub(crate) type Shares = BTreeMap<Uuid, Known>;

/// Follows the letters of one chat, in their order.
pub(crate) struct Following {
    pub chat: Uuid,
    pub me: Address,
    pub device: Uuid,
    pub shares: Shares,
}

impl Following {
    pub fn hear(&mut self, letter: Uuid, at: Timestamp, from: Address, content: &Content) {
        match content {
            Content::Location(share) => {
                let known = self.known((letter, at, from), share);
                self.shares.entry(letter).or_insert(known);
            }
            Content::LocationAgain { share, with } => {
                let since = match self.going_on(*share, at, from).map(|known| known.sharing.since) {
                    Some(since) => since,
                    // Somebody who came later, and was let in.
                    None if !self.shares.contains_key(share) => at,
                    None => return,
                };
                let known = self.known((*share, since, from), with);
                self.shares.insert(*share, known);
            }
            Content::LocationUntil { share, until } => {
                if let Some(known) = self.going_on(*share, at, from) {
                    known.sharing.until = *until;
                }
            }
            Content::LocationForAi { share, with_ai } => {
                if let Some(known) = self.going_on(*share, at, from) {
                    known.sharing.with_ai = *with_ai;
                }
            }
            Content::LocationEnds { share } => {
                if let Some(known) = self.going_on(*share, at, from) {
                    known.sharing.stopped = true;
                }
            }
            _ => {}
        }
    }

    /// A share that this person can still change. What is over stays over.
    fn going_on(&mut self, share: Uuid, at: Timestamp, from: Address) -> Option<&mut Known> {
        self.shares.get_mut(&share).filter(|known| known.sharing.from == from && !known.sharing.is_over(at))
    }

    fn known(&self, (id, since, from): (Uuid, Timestamp, Address), share: &Share) -> Known {
        let seen_by: Vec<Uuid> = share.key.keys.iter().map(|key| key.account).collect();
        let sharing = Sharing {
            id,
            chat: self.chat,
            from,
            device: share.device,
            is_from_here: from == self.me && share.device == self.device,
            since,
            until: share.until,
            stopped: false,
            can_see: seen_by.contains(&self.me.account),
            seen_by,
            with_ai: share.with_ai,
        };
        Known { sharing, signer: share.signer.clone(), key: share.key.clone() }
    }
}

/// Makes a key for a share that only these people can open.
pub(crate) fn new_key<'a>(
    crypto: &impl OpenMlsCrypto,
    chat: Uuid,
    share: Uuid,
    members: impl IntoIterator<Item = &'a Member>,
) -> Result<Sealed, Error> {
    let key = Zeroizing::new(hub_crypto::secret::random_bytes::<32>());
    // With the share it is for, so that nobody can pass it off as the key of another one.
    let sealed = Zeroizing::new([share.as_bytes().as_slice(), key.as_slice()].concat());
    envelope::seal(crypto, Purpose::Position, chat, members, &sealed)
}

/// Puts a position into an envelope for the AI.
pub(crate) fn seal_for_ai(
    crypto: &impl OpenMlsCrypto,
    ai: &Member,
    sharing: &Sharing,
    position: &Position,
) -> Result<Sealed, Error> {
    let Sharing { id, chat, until, ref seen_by, .. } = *sharing;
    let open = ForAi { share: id, position: *position, until, seen_by: seen_by.clone() };
    let mut open = serde_json::to_vec(&open).expect("plain data");
    open.resize(open.len().next_multiple_of(PADDING), b' ');
    envelope::seal(crypto, Purpose::ForAi, chat, [ai], &open)
}

pub(crate) fn open_for_ai(
    crypto: &impl OpenMlsCrypto,
    ai: &Identity,
    chat: Uuid,
    share: Uuid,
    sealed: &Sealed,
) -> Result<ForAi, Error> {
    let mine = sealed.keys.iter().find(|key| key.account == ai.address.account).ok_or(Error::NotInChat)?;
    let opened = envelope::open(crypto, Purpose::ForAi, chat, ai, &sealed.data, &mine.key)?;
    let opened: ForAi = serde_json::from_slice(&opened).map_err(|_| Error::Forged("a position that makes no sense"))?;
    if opened.share != share || !opened.position.is_on_earth() {
        return Err(Error::Forged("a position of something else"));
    }
    Ok(opened)
}

/// What travels to the hub, sealed.
#[derive(Serialize, Deserialize)]
struct Signed {
    /// Counts up, so that nobody can show an old position as the newest one.
    number: i64,
    position: Position,
}

/// What this device remembers about positions, for as long as the app is open.
#[derive(Default)]
pub(crate) struct Positions {
    /// Keys that were opened already, or did not open, with what they were sealed in.
    keys: HashMap<Uuid, (Sealed, Option<Locker>)>,
    /// The number of the newest position of each share.
    numbers: HashMap<Uuid, i64>,
}

impl Positions {
    /// Forgets everything about shares that are over.
    pub fn keep(&mut self, goes_on: impl Fn(Uuid) -> bool) {
        self.keys.retain(|share, _| goes_on(*share));
        self.numbers.retain(|share, _| goes_on(*share));
    }

    fn key(&mut self, crypto: &impl OpenMlsCrypto, me: &Identity, known: &Known) -> Option<&Locker> {
        let Sharing { id, chat, .. } = known.sharing;
        if self.keys.get(&id).is_none_or(|(sealed, _)| *sealed != known.key) {
            let locker = open_key(crypto, me, chat, id, &known.key);
            if let Err(error) = &locker {
                tracing::warn!("The key to a position does not open: {error}");
            }
            self.keys.insert(id, (known.key.clone(), locker.ok()));
        }
        self.keys.get(&id)?.1.as_ref()
    }

    pub fn seal(
        &mut self,
        device: &Device,
        known: &Known,
        epoch: u64,
        position: &Position,
    ) -> Result<NewPosition, Error> {
        let Sharing { id, chat, until, .. } = known.sharing;
        let last = self.numbers.get(&id).copied().unwrap_or(0);
        let number = Timestamp::now().as_millisecond().max(last + 1);
        let mut signed = serde_json::to_vec(&Signed { number, position: *position }).expect("plain data");
        // JSON does not mind spaces at the end.
        signed.resize(signed.len().next_multiple_of(PADDING), b' ');
        let signature = device.sign(&to_sign(chat, id, device.certificate.device, &signed))?;
        let locker = self.key(openmls_traits::OpenMlsProvider::crypto(&device.provider), &device.identity, known);
        let data = locker.ok_or(Error::Keys)?.seal(&place(chat, id), &[signature, signed].concat());
        self.numbers.insert(id, number);
        Ok(NewPosition { epoch, until, data: data.into(), for_ai: None })
    }

    /// Opens a position. `None` if it is the one that is known already, and an error if it is older, or not from the
    /// device that shares.
    pub fn open(&mut self, device: &Device, known: &Known, sealed: &SealedPosition) -> Result<Option<Position>, Error> {
        let Sharing { id, chat, .. } = known.sharing;
        let crypto = openmls_traits::OpenMlsProvider::crypto(&device.provider);
        let locker = self.key(crypto, &device.identity, known).ok_or(Error::Keys)?;
        let opened = locker
            .open(&place(chat, id), sealed.data.as_ref())
            .map_err(|_| Error::Forged("a position nobody sealed"))?;
        let (signature, signed) = opened.split_at_checked(SIGNATURE_BYTES).ok_or(Error::Forged("a short position"))?;
        let message = to_sign(chat, id, known.sharing.device, signed);
        crypto
            .verify_signature(SUITE.signature_algorithm(), &message, known.signer.as_ref(), signature)
            .map_err(|_| Error::Forged("a position from somebody else"))?;
        let Signed { number, position } =
            serde_json::from_slice(signed).map_err(|_| Error::Forged("a position that makes no sense"))?;
        if !position.is_on_earth() {
            return Err(Error::Forged("a position that is not on Earth"));
        }
        let last = self.numbers.get(&id).copied().unwrap_or(0);
        if number < last {
            return Err(Error::Forged("an old position"));
        }
        self.numbers.insert(id, number);
        Ok((number > last).then_some(position))
    }
}

/// Of ML-DSA-44.
const SIGNATURE_BYTES: usize = 2420;

fn open_key(
    crypto: &impl OpenMlsCrypto,
    me: &Identity,
    chat: Uuid,
    share: Uuid,
    sealed: &Sealed,
) -> Result<Locker, Error> {
    let mine = sealed.keys.iter().find(|key| key.account == me.address.account).ok_or(Error::NotInChat)?;
    let opened = Zeroizing::new(envelope::open(crypto, Purpose::Position, chat, me, &sealed.data, &mine.key)?);
    let key = opened.strip_prefix(share.as_bytes()).ok_or(Error::Forged("the key of another share"))?;
    let key = Zeroizing::new(<[u8; 32]>::try_from(key).map_err(|_| Error::Forged("a key of the wrong size"))?);
    Ok(Locker::new(&key))
}

fn place(chat: Uuid, share: Uuid) -> Vec<u8> {
    [b"private home hub position v1".as_slice(), chat.as_bytes(), share.as_bytes()].concat()
}

fn to_sign(chat: Uuid, share: Uuid, device: Uuid, signed: &[u8]) -> Vec<u8> {
    [place(chat, share).as_slice(), device.as_bytes(), signed].concat()
}
