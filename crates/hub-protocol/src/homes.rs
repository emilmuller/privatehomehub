//! Homes that are connected with this one.

use std::{fmt, str::FromStr};

use data_encoding::BASE64URL_NOPAD;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{HubKey, LinkError};

/// The topic of everything in here.
pub const HOMES: &str = "homes";

/// The area of what homes share that says who can be found, see [`HomeShare::area`].
pub const PEOPLE: &str = "people";

/// How long an invitation can be used.
pub const INVITATION_DAYS: i64 = 7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Homes {
    pub homes: Vec<OtherHome>,
    /// Invitations that nobody has used yet. Only owners see them.
    pub invitations: Vec<OpenInvitation>,
    /// People of this home for whom whoever asks decides whether other homes can find them.
    pub decides_for: Vec<Uuid>,
    /// What people of other homes can compare with what they see, see [`HubKey::short`].
    pub number: String,
    /// Whether this hub goes out into the internet for this. If not, it only finds homes on the same computer.
    pub is_online: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OtherHome {
    pub id: Uuid,
    pub name: String,
    /// The number of that home, which people there see as their own.
    pub number: String,
    pub since: Timestamp,
    pub state: HomeState,
    /// Everybody there who can be found from here.
    pub people: Vec<PersonElsewhere>,
    /// What this home shares with it. What others share privately is left out.
    pub shares: Vec<HomeShare>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "is")]
pub enum HomeState {
    Here,
    /// Its hub does not answer at the moment. What is sent waits here.
    Away {
        since: Option<Timestamp>,
    },
    /// They ended the connection. Nothing goes there any more.
    Ended {
        at: Timestamp,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonElsewhere {
    /// What this hub knows them by. It never collides with anybody's here, whatever the other hub says.
    pub id: Uuid,
    /// Their account on their own hub, if they have one.
    pub account: Option<Uuid>,
    pub name: String,
    /// Another one whenever the picture is another one.
    pub picture: Option<String>,
}

/// Something of this home that another one may see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeShare {
    pub id: Uuid,
    /// Which part of the hub it belongs to, such as [`PEOPLE`] or `calendar`.
    pub area: String,
    /// What it is in that part, usually an id.
    pub item: String,
    /// What people call it.
    pub label: String,
    /// The person who shared it.
    pub by: Option<Uuid>,
    pub since: Timestamp,
    /// Whether whoever asks can take it back.
    pub is_mine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenInvitation {
    pub id: Uuid,
    pub made_at: Timestamp,
    pub expires_at: Timestamp,
}

/// Who can be found from the other home from the beginning.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteHome {
    #[serde(default)]
    pub find: Vec<Uuid>,
}

/// The link is only shown once. The hub does not keep it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeInvitation {
    pub id: Uuid,
    pub link: String,
    pub expires_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectHome {
    pub link: String,
    /// People of this home who can be found from there.
    #[serde(default)]
    pub find: Vec<Uuid>,
}

/// Lets somebody be found from another home, or not any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetFind {
    pub person: Uuid,
    pub on: bool,
}

const PREFIX: &str = "homehub://home/";

/// An invitation to connect two homes. Whoever has it first can use it, once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeLink {
    /// What the family that invites calls its home.
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "k")]
    pub hub_key: HubKey,
    #[serde(rename = "s")]
    pub secret: String,
    /// Where to find the hub, as the hubs tell each other. Apps have no use for it.
    #[serde(rename = "p")]
    pub place: serde_json::Value,
    /// In seconds since 1970.
    #[serde(rename = "x")]
    pub expires_at: i64,
}

impl HomeLink {
    pub fn is_expired(&self) -> bool {
        Timestamp::now().as_second() > self.expires_at
    }
}

impl fmt::Display for HomeLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let json = serde_json::to_vec(self).map_err(|_| fmt::Error)?;
        write!(f, "{PREFIX}{}", BASE64URL_NOPAD.encode(&json))
    }
}

impl fmt::Debug for HomeLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HomeLink").field("name", &self.name).field("hub_key", &self.hub_key).finish_non_exhaustive()
    }
}

impl FromStr for HomeLink {
    type Err = LinkError;

    /// Finds the link in a whole message too, because that is what people copy.
    fn from_str(text: &str) -> Result<Self, LinkError> {
        let start = text.find(PREFIX).ok_or(LinkError)? + PREFIX.len();
        let is_code = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        let rest = &text[start..];
        let read = |code: String| {
            let json = BASE64URL_NOPAD.decode(code.as_bytes()).ok()?;
            serde_json::from_slice::<Self>(&json).ok()
        };
        // Either it ends at the first space, or something has wrapped it.
        read(rest.chars().take_while(is_code).collect())
            .or_else(|| read(rest.chars().filter(|c| !c.is_whitespace()).take_while(is_code).collect()))
            .ok_or(LinkError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_found_in_a_message() {
        let link = HomeLink {
            name: "The Hansens".into(),
            hub_key: HubKey([7; 32]),
            secret: "s3cret".into(),
            place: serde_json::json!({ "r": ["https://relay.example"] }),
            expires_at: 5,
        };
        let text = link.to_string();
        assert_eq!(text.parse(), Ok(link.clone()));
        assert_eq!(format!("Connect with us:\n\n{text}\n\nSee you!").parse(), Ok(link.clone()));
        assert_eq!(format!("{}\n  {}\n", &text[..50], &text[50..]).parse(), Ok(link));
        assert_eq!("homehub://join/AAAA".parse::<HomeLink>(), Err(LinkError));
    }
}
