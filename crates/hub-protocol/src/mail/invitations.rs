//! Invitations to something in a calendar (RFC 5546), as Google Calendar, Outlook and others send them by mail.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Party;
use crate::calendar::{EventDetails, When};

/// What somebody says to an invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    Maybe,
    No,
}

impl Answer {
    pub const ALL: [Self; 3] = [Self::Yes, Self::Maybe, Self::No];

    pub fn name(self) -> &'static str {
        match self {
            Self::Yes => "Yes",
            Self::Maybe => "Maybe",
            Self::No => "No",
        }
    }
}

/// Somebody who is invited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    #[serde(flatten)]
    pub party: Party,
    /// What they said, as far as whoever invites them knew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvitationState {
    /// Whoever invites them wants to know whether they come.
    Asks,
    /// Nobody asks. It is only something for the calendar, such as a booking.
    Offers,
    /// The person invites the others.
    Hosts,
    Cancelled,
    /// A later mail says something else about it.
    Outdated,
    Over,
}

/// How whoever invites the person knows their answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Told {
    /// The hub sends it in a moment. Until then it can be taken back.
    Soon,
    Sent,
    /// The person said it in another program.
    Elsewhere,
}

/// Something that a mail asks the person to come to, or that it has for their calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invitation {
    pub state: InvitationState,
    /// The calendar in it is the one that it is in, or would go into.
    pub details: EventDetails,
    /// The next time that it happens, on the clocks at home.
    pub when: When,
    /// How it repeats, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeats: Option<String>,
    /// Whoever invites them, who also gets the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Party>,
    /// The others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guests: Vec<Guest>,
    /// Where it takes place on the internet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// What the person said. If it was cancelled, what they had said before that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told: Option<Told>,
    /// The event, if it is in one of their calendars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Uuid>,
    /// When it was before, if that is what changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<When>,
    /// What else they have that day, in order. None if nobody knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plans: Option<Vec<DayPlan>>,
    /// How many different events there are in the file. The others are not described here.
    #[serde(default = "one")]
    pub events: u32,
}

/// Something else that somebody has on the day of an invitation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayPlan {
    pub title: String,
    pub when: When,
    /// Whether it is at the same time.
    pub clashes: bool,
}

impl Invitation {
    /// Whether somebody still has to answer it.
    pub fn waits(&self) -> bool {
        self.state == InvitationState::Asks && self.answer.is_none()
    }

    /// What they have at that time.
    pub fn clash(&self) -> Option<&str> {
        self.plans.iter().flatten().find(|plan| plan.clashes).map(|plan| plan.title.as_str())
    }
}

fn one() -> u32 {
    1
}

/// Says yes, maybe or no to the invitation in a mail, or puts what it has into the calendar. Whoever invited them gets a mail
/// a moment later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerInvitation {
    pub answer: Answer,
    /// A few words to go with it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
}
