//! Meetings that people without an account join with a link. The link itself and who the guests are stay between them
//! and the devices in the chat, see the crate `hub-meet`.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Bytes;

/// What an app hears of when somebody asks to join a meeting, or a guest comes or goes.
pub const GUESTS: &str = "guests";

/// What a device needs from the hub to make a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestDoor {
    /// The page that guests open, if it is not the usual one.
    #[serde(default)]
    pub page: Option<String>,
    /// The key by which the relay knows the hub.
    pub key: Bytes,
    /// The relay where the hub and the guests meet.
    pub relay: String,
}

/// When there is a meeting, as somebody planned it in the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingTime {
    pub starts: Timestamp,
    pub ends: Timestamp,
}

/// What the hub gets to know about a link, which is not enough to join with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewGuestLink {
    pub id: Uuid,
    /// The part of the link's keys that lets the hub talk to guests.
    pub key: Bytes,
    /// What guests see before they join. Only they can open it.
    pub card: Bytes,
    pub relay: String,
    /// When it stops working. A link without that belongs to the calendar: it works around the time of every event with
    /// a meeting in this chat, and while somebody from the chat is in the call.
    #[serde(default)]
    pub until: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestStage {
    /// Asks to join.
    Waiting,
    Admitted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    pub id: Uuid,
    pub chat: Uuid,
    pub link: Uuid,
    /// Who they say they are. Only the devices in the chat can open it.
    pub visitor: Bytes,
    pub stage: GuestStage,
    pub is_in_call: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Admit,
    /// Also ends the call for somebody who is in it already.
    Deny,
}
