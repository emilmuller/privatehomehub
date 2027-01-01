//! Homes that are connected with this one.

use std::{fmt, str::FromStr};

use data_encoding::BASE64URL_NOPAD;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, HubKey, LinkError, link::find_link};

/// The topic of everything in here.
pub const HOMES: &str = "homes";

/// The area of what homes share that says who can be found, see [`HomeShare::area`].
pub const PEOPLE: &str = "people";

/// What the list of shares calls calendars, albums, folders and files, and pages. Homes tell each other of changes by the same
/// words.
pub const CALENDARS: &str = "calendars";
pub const ALBUMS: &str = "photos";
pub const FILES: &str = "files";
/// Pages that the assistant builds.
pub const SCREENS: &str = "screens";
/// People and businesses outside the home. Only for the people at home, like whatever follows.
pub const CONTACTS: &str = "contacts";
/// Anything else that has a row in `entities`, such as a list.
pub const THINGS: &str = "things";
/// Pages of the wiki. Only for the people at home, too.
pub const WIKI: &str = "wiki";
/// What the smart home does automatically.
pub const AUTOMATIONS: &str = "automations";
/// What no other home can have.
pub const ONLY_AT_HOME: [&str; 4] = [CONTACTS, THINGS, WIKI, AUTOMATIONS];

/// How long an invitation can be used.
pub const INVITATION_DAYS: i64 = 7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Homes {
    pub homes: Vec<OtherHome>,
    /// Everything that anybody with a link can open, as far as whoever asks can see it.
    #[serde(default)]
    pub links: Vec<Linked>,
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
    /// How the two hubs are connected right now.
    #[serde(default)]
    pub way: Option<Way>,
    /// Everybody there who can be found from here.
    pub people: Vec<PersonElsewhere>,
    /// What this home shares with it. What others share privately is left out.
    pub shares: Vec<HomeShare>,
    /// What it shares with this home.
    #[serde(default)]
    pub received: Vec<Received>,
    /// What its hub runs. Nothing until it has said so.
    #[serde(default)]
    pub software: Option<Software>,
    /// What only one of the two hubs knows. Nothing of it can be shared between them.
    #[serde(default)]
    pub only: OnlyOne,
    /// Its hub answers, but one of the two is too old for the other one.
    #[serde(default)]
    pub needs_update: bool,
}

/// The program that a hub runs, in its own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Software {
    /// Such as `Private Home Hub`. Somebody's own version has a name of its own.
    pub name: String,
    pub version: String,
    /// Where its code is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Something that homes can do with each other if both of their hubs know it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feature {
    /// Always the same for the same thing, see [`crate::known::is_name`]. What works another way has another name.
    pub name: String,
    /// What people call it. Those in the specification need none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What it does and how it works, for people and assistants who do not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Where its code is, such as a branch or a commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Feature {
    /// One of the specification, which says everything else about it.
    pub fn known(name: &str) -> Self {
        Self { name: name.into(), ..Self::default() }
    }

    /// What to call it on a screen.
    pub fn title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnlyOne {
    pub here: Vec<Feature>,
    pub there: Vec<Feature>,
}

/// How everything gets from one hub to another. A relay cannot open any of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "is")]
pub enum Way {
    Direct,
    Relay { host: String },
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

/// What another home can do with something, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Only see when somebody is busy, and not with what.
    Busy,
    #[default]
    Read,
    /// Change it, and add to it.
    Edit,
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
    #[serde(default)]
    pub access: Access,
    /// The person who shared it.
    pub by: Option<Uuid>,
    pub since: Timestamp,
    /// Whether whoever asks can take it back.
    pub is_mine: bool,
}

/// Something of another home that this one may see. Everybody at home does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Received {
    /// What this hub knows it by. It never collides with anything here, whatever the other hub says.
    pub id: Uuid,
    /// Which part of the hub it belongs to, as in [`HomeShare::area`].
    pub area: String,
    /// Whether this hub has the [`Feature`] with the name of the area. If not, it only knows that the thing is there, and
    /// [`OnlyOne::there`] says what kind of thing it is.
    #[serde(default = "yes")]
    pub is_supported: bool,
    pub name: String,
    /// One emoji, or the name of an icon.
    #[serde(default)]
    pub icon: Option<String>,
    pub access: Access,
    /// Who shared it, if they can be found from here, see [`OtherHome::people`].
    #[serde(default)]
    pub by: Option<Uuid>,
    pub since: Timestamp,
    /// Somebody here took it off their pages. The other home does not hear of that.
    #[serde(default)]
    pub is_hidden: bool,
}

fn yes() -> bool {
    true
}

/// Something that can be shared, and who sees it here and in other homes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sharing {
    pub name: String,
    /// Who at home sees it.
    pub audience: Audience,
    /// Whether whoever asks can change that, see [`ShowTo`].
    pub can_move: bool,
    /// Why whoever asks can't hide it from anyone who sees it now, if that is so. With `can_move`, they can show it to more
    /// people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_stays: Option<String>,
    /// What another home can be allowed to do with it, from the least to the most.
    pub ways: Vec<Access>,
    /// If that is nothing, why.
    #[serde(default)]
    pub why_not: Option<String>,
    pub with: Vec<SharedWith>,
    /// Homes whose hubs do not know such a thing. They would only see its name.
    #[serde(default)]
    pub unsupported_by: Vec<Uuid>,
    /// The link that opens it for anybody who has it.
    #[serde(default)]
    pub link: LinkState,
}

/// Whether anybody can open something in a browser, without an account and without a hub of their own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "is")]
pub enum LinkState {
    On(OpenLink),
    Off,
    /// There can't be one now, and why.
    Not {
        why: String,
        /// Whether that is a web address, and whoever asks can set one up.
        #[serde(default)]
        can_set_up: bool,
    },
    /// Browsers can't show anything of this kind.
    #[default]
    #[serde(other)]
    Never,
}

impl LinkState {
    pub fn on(&self) -> Option<&OpenLink> {
        match self {
            Self::On(link) => Some(link),
            Self::Off | Self::Not { .. } | Self::Never => None,
        }
    }
}

/// A link with which anybody can open something in a browser. The link itself is a secret, see [`LinkAddress`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenLink {
    pub id: Uuid,
    /// The person who made it.
    pub by: Option<Uuid>,
    pub since: Timestamp,
    /// When it stops working. `None` if it works until somebody turns it off.
    #[serde(default)]
    pub until: Option<Timestamp>,
    /// How often somebody has opened it, and when the last time was.
    #[serde(default)]
    pub opened: u32,
    #[serde(default)]
    pub opened_at: Option<Timestamp>,
}

/// Makes a link for something, or changes how long the one that is there works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MakeLink {
    #[serde(default)]
    pub until: Option<Timestamp>,
}

/// The link itself. Whoever has it can open the thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkAddress {
    pub address: String,
}

/// Something that anybody with a link can open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linked {
    /// Which part of the hub it belongs to, as in [`HomeShare::area`].
    pub area: String,
    pub item: String,
    /// What people call it.
    pub label: String,
    pub link: OpenLink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedWith {
    pub home: Uuid,
    pub access: Access,
    /// The person who shared it.
    pub by: Option<Uuid>,
    pub since: Timestamp,
    /// Whether it shows more now than when it was shared, such as a page that reads something else too. The other home
    /// does not see it until somebody shares it again.
    #[serde(default)]
    pub shows_more: bool,
}

/// Lets these people at home see something from now on, and nobody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowTo {
    pub audience: Audience,
}

/// Lets another home see something, or changes what it can do with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ShareWith {
    #[serde(default)]
    pub access: Access,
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

    fn from_str(text: &str) -> Result<Self, LinkError> {
        find_link(text, PREFIX).ok_or(LinkError)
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
