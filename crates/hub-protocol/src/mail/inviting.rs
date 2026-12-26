//! Inviting others by mail to an event in the calendar (RFC 5546), and what they say. The other side of it is in
//! [`Invitation`](super::Invitation).

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Answer, Party};
use crate::calendar::When;

/// What somebody has to hear about an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum News {
    /// Nobody has asked them yet.
    Invite,
    /// It is not as they know it.
    Update,
    /// It does not take place, or not with them.
    Cancel,
}

/// What is different about an event since its guests have heard of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Changed {
    Title,
    Time,
    Place,
    Notes,
}

/// A mail about an event for its guests. The hub writes it when it goes out, so it always says how the event is then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tells {
    pub event: Uuid,
    pub news: News,
}

/// Who comes to an event from outside the home, and what they know about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestList {
    /// What the event is called, or was if it is gone.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// When it is, for something that repeats the next time. None if it is gone from the calendar or cancelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    /// Where the invitations come from. None if the person has not invited anybody yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<Uuid>,
    /// Whoever invites people to it instead of the person: somebody else at home, or somebody from outside. Only one can,
    /// because the calendars of the guests listen to nobody else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub guests: Vec<EventGuest>,
    /// What is different since the guests have heard of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<Changed>,
    /// It is over, or it was cancelled before anybody was invited, so nobody has to hear of it any more.
    #[serde(default)]
    pub is_over: bool,
}

impl GuestList {
    /// Those who have to hear something, and do not already get a mail about it.
    pub fn waiting(&self) -> impl Iterator<Item = (&EventGuest, News)> {
        let is_open = !self.is_over && self.host.is_none();
        self.guests
            .iter()
            .filter(move |guest| is_open && guest.party.is_some() && !guest.is_on_its_way)
            .filter_map(|guest| Some((guest, guest.news?)))
    }

    /// Whether those who were invited know something that is wrong now.
    pub fn is_outdated(&self) -> bool {
        self.waiting().any(|(_, news)| news != News::Invite)
    }
}

/// A contact who comes to an event, or was invited to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventGuest {
    pub contact: Uuid,
    /// What they are called in the contacts.
    pub name: String,
    /// Where their mail goes. None if nobody knows their address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party: Option<Party>,
    /// Whether they have got an invitation.
    #[serde(default)]
    pub is_invited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// What they wrote with it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news: Option<News>,
    /// A mail to them goes out in a moment, or as soon as it can.
    #[serde(default)]
    pub is_on_its_way: bool,
}

/// Sends the guests of an event what they do not know yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TellGuests {
    /// From which mailbox, if nobody was invited yet. Without one, it is the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<Uuid>,
    /// A few words to go with it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    /// Where they can join on the internet. Only the app of somebody who is in the meeting knows that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Nobody gets a mail. The hub does not ask about it again until something else changes.
    #[serde(default)]
    pub quietly: bool,
}

/// What somebody says to an invitation of the person, in a mail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestAnswer {
    pub guest: Party,
    /// None if they only suggest another time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    pub title: String,
    /// When it is, or when they would like it to be.
    pub when: When,
    #[serde(default)]
    pub suggests: bool,
    /// The event, if the hub sent the invitation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Uuid>,
    pub heard: Heard,
}

/// Whether the hub believes an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Heard {
    Yes,
    /// It is only about one time of something that repeats.
    Once,
    /// They answered before the event was moved.
    Earlier,
    /// Nobody can tell that it comes from somebody who is invited.
    Unknown,
    /// The hub did not send the invitation. The person did that in another program.
    Elsewhere,
}
