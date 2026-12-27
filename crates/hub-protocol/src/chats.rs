//! Chats between people. The hub passes letters on and keeps them in order, but cannot open them.
//!
//! What the hub does see is who is in a chat, when somebody writes, how far everybody has read, and which chats they
//! pinned or muted.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Bytes, Era, HubKey, known::More};

/// Who somebody is in chats: a home and an account in it. The account alone would not do, because each hub makes up its
/// own, and could make up one of another home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Address {
    pub home: HubKey,
    pub account: Uuid,
}

impl Address {
    /// One id for both, to tell people apart on a screen.
    pub fn mark(&self) -> Uuid {
        NewChat::id_of(self.home, self.account.as_bytes())
    }
}

/// The public half of the keys that make somebody themselves in chats. Both halves follow from the account key, so all
/// devices of a person have the same identity and the hub cannot make one up unnoticed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIdentity {
    /// Vouches for the devices of the person. ML-DSA-65.
    pub signing: Bytes,
    /// Seals something so that only this person can open it. X-Wing, which is X25519 and ML-KEM-768 together.
    pub sealing: Bytes,
}

/// Somebody one can chat with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub address: Address,
    /// What their home is called.
    pub home: String,
    /// What this hub knows the person by, also if they live elsewhere. `None` for the AI of the home.
    pub person: Option<Uuid>,
    pub name: String,
    /// `None` until this person used an app that knows chats.
    pub identity: Option<PublicIdentity>,
}

impl Contact {
    pub fn is_ai(&self) -> bool {
        self.person.is_none()
    }
}

/// What the hub knows about a chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chat {
    pub id: Uuid,
    /// The number of the letter with the newest change of the group, or zero if there was none yet. Letters have to be
    /// sealed for the group as it is since then.
    pub epoch: u64,
    /// The number of the newest letter.
    pub last: i64,
    /// The home whose hub keeps the chat and gives its letters their order.
    pub keeper: HubKey,
    /// The era of that hub.
    #[serde(default)]
    pub era: Option<Era>,
    /// What its id is made of, see [`NewChat::seed`].
    #[serde(default)]
    pub seed: Option<Bytes>,
    /// Homes with somebody in the chat whose hubs do not answer at the moment. While the keeper is among them, nothing
    /// can be sent.
    #[serde(default)]
    pub away: Vec<HubKey>,
    /// Whoever asks is a child and needs permission to be in a chat with everybody in here. Until then, the hub says
    /// nothing else about it and takes nothing for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_locked: bool,
    /// Everybody in the chat, with what they have read.
    pub members: Vec<ChatMember>,
    /// What whoever asks wants with it.
    #[serde(default)]
    pub options: ChatOptions,
}

impl Chat {
    pub fn is_out_of_reach(&self) -> bool {
        self.away.contains(&self.keeper)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMember {
    pub address: Address,
    /// The number of the newest letter this person has seen.
    pub read: i64,
    /// Devices that are in the chat and still signed in.
    pub devices: Vec<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LetterKind {
    /// The group changed: other people, another name, or simply new keys.
    Change,
    /// Something a person sent, or their app did for them. Devices find out by themselves what it is, so this also stands
    /// for a word that nobody here knows.
    #[serde(other)]
    Message,
}

/// Something that everybody in a chat gets, in the same order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Letter {
    /// Grows within the chat and is never used twice, not even after the hub was restored from a backup.
    pub number: i64,
    /// The number of the letter before it, or zero for the first one. A device that has read another one last missed
    /// something, or knows something that the hub lost.
    #[serde(default)]
    pub previous: Option<i64>,
    pub id: Uuid,
    pub kind: LetterKind,
    pub device: Uuid,
    pub at: Timestamp,
    pub data: Bytes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<Spot>,
    #[serde(default, skip_serializing_if = "More::is_empty")]
    pub more: More,
}

impl Letter {
    /// Where what it says belongs in the chat.
    pub fn spot(&self) -> Spot {
        self.again.unwrap_or(Spot { number: self.number, at: self.at })
    }
}

/// Where a message stands in a chat. It keeps its spot when it has to be sent a second time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot {
    pub number: i64,
    pub at: Timestamp,
}

/// Something only some people can open, whichever device they use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub data: Bytes,
    /// The key to `data`, sealed for each of them.
    pub keys: Vec<SealedKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedKey {
    pub address: Address,
    pub key: Bytes,
}

/// How things are after a change of the group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    /// The way into the chat for devices that are not in it yet. Only members can open it.
    pub door: Sealed,
    /// Everybody in the chat from now on.
    pub members: Vec<Address>,
    /// Every device in the chat from now on.
    pub devices: Vec<Uuid>,
    /// AIs that may come in later, whoever brings them. Only their own home can name them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected: Vec<Address>,
}

/// Starts a chat with the sending device in it. The devices of the others come in through the door.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewChat {
    pub id: Uuid,
    /// The home whose hub is to keep the chat.
    pub keeper: HubKey,
    /// The id is made of this and the keeper, see [`NewChat::id_of`].
    pub seed: Bytes,
    pub change: Change,
}

impl NewChat {
    /// The id of a chat says which hub keeps it, so no other hub can pretend to have it.
    pub fn id_of(keeper: HubKey, seed: &[u8]) -> Uuid {
        let hash = Sha256::new().chain_update(keeper.0).chain_update(seed).finalize();
        Uuid::new_v8(hash[..16].try_into().expect("SHA-256 is longer"))
    }

    /// Who keeps the chat between two people, and what its id is made of. Both come to the same answer, so there is
    /// never a second one.
    pub fn seed_of_two(one: Address, other: Address) -> (HubKey, Vec<u8>) {
        let mut both = [one, other];
        both.sort();
        let seed = both.map(|address| [address.home.0.as_slice(), address.account.as_bytes()].concat()).concat();
        (both[0].home, seed)
    }

    /// The id of the chat between two people, which may not have begun yet.
    pub fn id_of_two(one: Address, other: Address) -> Uuid {
        let (keeper, seed) = Self::seed_of_two(one, other);
        Self::id_of(keeper, &seed)
    }

    /// The two people whose chat this is, if it is the one between two. Anybody could work out its id, so the hub lets
    /// only these two start it. Otherwise somebody else could be in it before them.
    pub fn two(&self) -> Option<[Address; 2]> {
        let ([one, other], []) = self.seed.0.as_chunks::<48>() else { return None };
        let address = |bytes: &[u8; 48]| {
            let (home, account) = bytes.split_first_chunk().expect("48 is more than 32");
            Address { home: HubKey(*home), account: Uuid::from_slice(account).expect("16 are left") }
        };
        Some([address(one), address(other)])
    }
}

/// Sending the same letter twice is harmless: the second time only repeats the answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewLetter {
    pub id: Uuid,
    /// The epoch it is sealed for. If that is not the current one, the hub answers with a conflict.
    pub epoch: u64,
    pub data: Bytes,
    /// Set if the letter changes the group.
    pub change: Option<Change>,
    /// The same message for the people in the chat, for devices that they do not have yet.
    pub copy: Option<Sealed>,
    /// Set if it was sent before, to a hub that has lost it since: the spot it had. Some already know it by its id, and
    /// nobody should do again what it asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<Spot>,
    /// Set if whoever writes it has not necessarily read what is above. People have, but AIs say by themselves how far
    /// they are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// What newer versions tell each other about it, by the name of the feature. Every hub on the way passes it on as it
    /// is, and can read it. What is only for the people in the chat belongs into `data`.
    #[serde(default, skip_serializing_if = "More::is_empty")]
    pub more: More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Posted {
    pub number: i64,
    pub at: Timestamp,
}

/// The current way into a chat for one person.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatDoor {
    pub epoch: u64,
    /// The newest letter. Those who come in now can read what follows it.
    pub last: i64,
    pub data: Bytes,
    pub key: Bytes,
}

/// A message in somebody's own archive. Only their devices can open it. It lets a new device show old messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Archived {
    pub chat: Uuid,
    /// The letter it came with.
    pub letter: Uuid,
    pub number: i64,
    pub at: Timestamp,
    pub data: Bytes,
    /// Set for a copy from whoever wrote the message. None of this person's devices has seen it yet.
    pub key: Option<Bytes>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivePage {
    /// What a device put into the archive in another era may have to go there again.
    #[serde(default)]
    pub era: Option<Era>,
    pub items: Vec<Archived>,
    /// Where to go on reading.
    pub next: i64,
    pub more: bool,
}

/// How somebody wants to have a chat, on all of their devices. Nobody else hears of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChatOptions {
    /// It stays above the others.
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<Mute>,
}

impl ChatOptions {
    /// Nothing is said about new messages then.
    pub fn is_muted(&self, now: Timestamp) -> bool {
        match self.mute {
            None => false,
            Some(Mute::Always) => true,
            Some(Mute::Until(end)) => now < end,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mute {
    Always,
    Until(Timestamp),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ReadUpTo {
    pub number: i64,
}

/// Where somebody is, for those they share it with. The hub cannot open it, and only keeps the newest one, in memory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPosition {
    /// The epoch of the chat. If that is not the current one, the hub answers with a conflict: somebody may have left.
    pub epoch: u64,
    /// When the hub should forget it at the latest.
    pub until: Option<Timestamp>,
    pub data: Bytes,
    /// The same for the AI of the home, if it may know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_ai: Option<Sealed>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SealedPosition {
    pub chat: Uuid,
    pub share: Uuid,
    pub data: Bytes,
}

/// What an app hears of when somebody in one of its chats has moved.
pub const POSITIONS: &str = "positions";

/// Something that only matters now, such as that somebody calls. The hub cannot open it and forgets it soon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewSignal {
    /// The epoch of the chat. If that is not the current one, the hub answers with a conflict.
    pub epoch: u64,
    /// Set if it is about something that changes all the time. The hub forgets the one before about the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<Uuid>,
    pub data: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SealedSignal {
    /// Counts up.
    pub number: i64,
    pub chat: Uuid,
    pub address: Address,
    pub device: Uuid,
    pub epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<Uuid>,
    pub data: Bytes,
}

/// What an app hears of when another device has sent a signal.
pub const SIGNALS: &str = "signals";

/// A device wants to be in the call of a group. The hub passes on what everybody says, without being able to open it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinCall {
    /// The number of the call if there is none yet, and this device begins it.
    pub call: Uuid,
    pub video: bool,
    /// The part of the device in the call, 16 random bytes.
    pub part: Bytes,
    /// How to reach the device. Only `hub-line` understands it.
    pub terms: serde_json::Value,
    /// Set when the device is not at home. Its packets come over the way it has to the hub, under this number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinedCall {
    pub call: Uuid,
    pub seat: u16,
    /// How to reach the hub.
    pub terms: serde_json::Value,
    /// Everybody who is in it already. Empty if this device begins the call.
    pub others: Vec<Address>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftCall {
    /// Whoever leaves last writes into the chat that there was a call.
    pub was_last: bool,
    /// How long people talked. `None` if nobody else came.
    pub seconds: Option<u32>,
}

/// A call that is going on in a group, for everybody who may come in later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoingCall {
    pub chat: Uuid,
    pub call: Uuid,
    pub video: bool,
    pub people: Vec<Address>,
    /// How many came with a link.
    #[serde(default)]
    pub guests: usize,
    pub seconds: u32,
}

/// What an app hears of when somebody comes into the call of a group or leaves it.
pub const CALLS: &str = "calls";

/// What an app hears of in [`crate::Changed`] when there is a new chat or letter, or somebody has read one.
pub const CHATS: &str = "chats";

/// What an app hears of when a device of the same person has put something into the archive.
pub const ARCHIVE: &str = "chat_archive";
/// The same for new people to chat with, and for people with new keys. The [`crate::contacts`] of the family are something
/// else, and have a table with that name.
pub const CONTACTS: &str = "chat_people";

/// Somebody is writing at this moment. An app hears it as a topic of its own, because there is nothing to ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Writing {
    pub chat: Uuid,
    pub address: Address,
}

impl Writing {
    pub fn topic(&self) -> String {
        let Address { home, account } = self.address;
        format!("writing/{}/{home}/{account}", self.chat)
    }

    pub fn from_topic(topic: &str) -> Option<Self> {
        let mut parts = topic.strip_prefix("writing/")?.splitn(3, '/');
        let chat = parts.next()?.parse().ok()?;
        let address = Address { home: parts.next()?.parse().ok()?, account: parts.next()?.parse().ok()? };
        Some(Self { chat, address })
    }
}

/// Changes when somebody brought a chat along from another app.
pub const OLD_CHATS: &str = "old_chats";

/// A chat from another app that somebody brought along. Only their own devices can open it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OldChatCover {
    pub id: Uuid,
    pub version: i64,
    /// Sealed: what the chat is and which pages it has.
    pub data: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewOldChatCover {
    /// The one it replaces, or zero.
    pub version: i64,
    pub data: Bytes,
    /// All pages the chat has from now on. The hub deletes the others.
    pub pages: Vec<Uuid>,
    /// All files it has, to have the others deleted. Not set while more are on their way.
    pub files: Option<Vec<Uuid>>,
}
