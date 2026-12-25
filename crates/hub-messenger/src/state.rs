//! What everybody in a chat agrees on. It is part of the group itself, so all devices always have the same version and
//! nobody outside can change it, not even the hub that passes it on.

use std::fmt;

use hub_protocol::{Bytes, chats::PublicIdentity};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Error, identity::Address};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatState {
    pub kind: ChatKind,
    /// Empty for a chat of two, and for a group that nobody has given a name.
    #[serde(default)]
    pub title: String,
    /// An emoji that stands for the group.
    #[serde(default)]
    pub emoji: String,
    /// A photo that stands for the group. There is only one of the two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<Photo>,
    pub members: Vec<Member>,
    /// With this, people without an account can ask to join the calls of the chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<MeetingLink>,
    /// When somebody last changed any of this. It tells which of two states is newer after the hub went back to a
    /// backup.
    #[serde(default)]
    pub changed: Timestamp,
    /// What a newer app says about the chat. It stays there when this one changes something else.
    #[serde(flatten)]
    pub newer: Map<String, Value>,
}

/// What stands for a chat wherever it is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Emblem {
    /// The pictures of those who are in it.
    #[default]
    Members,
    Emoji(String),
    Photo(Photo),
}

/// A photo that the hub keeps like the files in messages: sealed with a key that only those in the chat have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Photo {
    /// Another photo has another id.
    pub id: Uuid,
    pub key: Bytes,
    /// Who gave it to the hub. Their devices delete it there when another one takes its place.
    pub from: Address,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingLink {
    /// The whole link. It has keys in it, which the hub must not see.
    pub link: String,
    /// When it stops working. `None` if that depends on an event in the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
}

impl MeetingLink {
    pub fn is_over(&self, now: Timestamp) -> bool {
        self.until.is_some_and(|until| until <= now)
    }
}

impl fmt::Debug for MeetingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingLink").field("until", &self.until).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    /// Two people. The AI may join them, but nobody else.
    Direct,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub address: Address,
    /// For somebody whose home does not tell us their name.
    pub name: String,
    /// What that home is called.
    #[serde(default)]
    pub home: String,
    pub identity: PublicIdentity,
    pub role: MemberRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    /// May also remove others.
    Admin,
    Member,
    /// The AI of a home. Everybody can let it in and send it away.
    Ai,
}

impl ChatState {
    pub fn member(&self, address: Address) -> Option<&Member> {
        self.members.iter().find(|member| member.address == address)
    }

    pub fn ai(&self) -> Option<&Member> {
        self.members.iter().find(|member| member.role == MemberRole::Ai)
    }

    pub fn emblem(&self) -> Emblem {
        match &self.photo {
            Some(photo) => Emblem::Photo(photo.clone()),
            None if self.emoji.is_empty() => Emblem::Members,
            None => Emblem::Emoji(self.emoji.clone()),
        }
    }

    pub(crate) fn show(&mut self, emblem: Emblem) {
        (self.emoji, self.photo) = match emblem {
            Emblem::Members => Default::default(),
            Emblem::Emoji(emoji) => (emoji, None),
            Emblem::Photo(photo) => (String::new(), Some(photo)),
        };
    }

    pub fn addresses(&self) -> Vec<Address> {
        self.members.iter().map(|member| member.address).collect()
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("plain data")
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        serde_json::from_slice(bytes).map_err(|_| Error::Forged("a chat that says nothing about itself"))
    }

    /// Who looks after a group when the last admin has gone: whoever has been in it for the longest time. Everybody
    /// comes to the same answer, so nobody can choose themselves.
    pub(crate) fn heir(&self) -> Option<Address> {
        let is_orphan = self.kind == ChatKind::Group && self.members.iter().all(|m| m.role != MemberRole::Admin);
        self.members.iter().find(|member| is_orphan && member.role == MemberRole::Member).map(|member| member.address)
    }

    /// Whether this member may turn the chat into `next`. Every device decides this for itself, because the hub cannot
    /// and should not. `leaving` are members who said that they want to go.
    pub(crate) fn may_become(&self, next: &Self, by: Address, leaving: &[Address]) -> Result<(), Error> {
        let refuse = |why| Err(Error::Forged(why));
        let Some(author) = self.member(by) else { return refuse("a change by someone who is not in the chat") };
        if author.role == MemberRole::Ai && self != next {
            return refuse("a change by the AI");
        }
        if self.kind != next.kind {
            return refuse("another kind of chat");
        }
        let mut left = self.clone();
        left.members.retain(|member| next.member(member.address).is_some());
        let heir = left.heir();
        for (at, member) in next.members.iter().enumerate() {
            if next.members[..at].iter().any(|other| other.address == member.address) {
                return refuse("someone who is there twice");
            }
            match self.member(member.address) {
                Some(_) if heir == Some(member.address) && member.role == MemberRole::Admin => {}
                Some(before) if before.role != member.role && author.role != MemberRole::Admin => {
                    return refuse("a new role that only an admin can give");
                }
                Some(before) if (before.role == MemberRole::Ai) != (member.role == MemberRole::Ai) => {
                    return refuse("an AI that pretends to be a person");
                }
                None if member.role == MemberRole::Admin && author.role != MemberRole::Admin => {
                    return refuse("a new admin that only an admin can add");
                }
                None if self.kind == ChatKind::Direct && member.role != MemberRole::Ai => {
                    return refuse("a third person in a chat of two");
                }
                _ => {}
            }
        }
        if next.members.iter().filter(|member| member.role == MemberRole::Ai).count() > 1 {
            return refuse("a second AI");
        }
        let gone = self.members.iter().filter(|member| next.member(member.address).is_none());
        for member in gone {
            let may = member.role == MemberRole::Ai
                || leaving.contains(&member.address)
                || (author.role == MemberRole::Admin && self.kind == ChatKind::Group);
            if !may {
                return refuse("someone removed by a member who may not do that");
            }
        }
        Ok(())
    }
}
