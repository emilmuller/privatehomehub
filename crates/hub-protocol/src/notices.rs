//! What the hub noticed that somebody may want to do something about.
//!
//! Every part of the hub can notice something: that nobody is free to fetch a child, that a letter waits for an answer,
//! that a chore is late. They all say it in this one shape, so that every app shows them the same way, and the assistant
//! knows them too.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// What changes when somebody has waved something off, or when a part noticed something by itself. What a notice is made
/// from, such as events, has topics of its own.
pub const NOTICES: &str = "notices";

/// So many in front of everything else. More would be a list of worries.
pub const IN_FRONT: usize = 3;

/// The kind of notice that tells people who may get at what is private to them, whichever part noticed it. Nobody can turn
/// it off, because that may be somebody else at an open computer.
pub const ACCESS: &str = "access";

/// One thing that somebody noticed. It is true now: when it is no longer, it is no longer there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    /// The same for as long as it is about the same. It begins with the part that noticed it, such as `day:`.
    pub id: String,
    /// What sort of thing it is, such as `nobody-free`. People can say that they do not want to hear of a sort.
    pub kind: String,
    /// One emoji.
    pub icon: String,
    /// What is the matter, in a few words, such as `Nobody can take Leo to the dentist`.
    pub title: String,
    /// The rest of it, in one sentence at most.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    pub weight: Weight,
    /// When it matters. Not every notice has a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
    /// Who it is about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<Uuid>,
    /// Whether it comes from something that only the one who looks can see. Nobody may say it where others hear it.
    #[serde(default)]
    pub private: bool,
    /// What it is about. When two parts notice the same, only one of them is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<Thing>,
    /// Where to look at it, when that is not [`about`](Self::about).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<Thing>,
    /// What can be done about it with one press, best first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presses: Vec<Press>,
}

impl Notice {
    /// Whether people can say that they do not want to hear of this kind.
    pub fn can_be_turned_off(&self) -> bool {
        let kind = self.kind.rsplit_once(':').map_or(&*self.kind, |(_, kind)| kind);
        self.weight < Weight::Danger && kind != ACCESS
    }
}

/// How much it matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    /// Good to know.
    #[default]
    Note,
    /// Something goes wrong if nobody does anything.
    Matters,
    /// And it does so soon. From here on, the apps also show it as a notification of the system.
    Urgent,
    /// Somebody may get hurt, or the house damaged. Everyone hears of it at once, and nobody can turn that off.
    Danger,
}

/// Anything that an app can open.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Thing {
    pub kind: ThingKind,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThingKind {
    /// The id is the one of an event. After an `@` it can have the day, such as `…@2027-01-04`, for one that repeats.
    Event,
    /// A day on the calendar, such as `2027-01-04`.
    Day,
    /// A letter that was handed in.
    Paper,
    /// A conversation by mail.
    Mail,
    /// Several conversations by mail. The id is the name of a [`Place`](crate::mail::Place), such as `to_answer`.
    MailList,
    /// An email that somebody writes, or that could not be sent.
    Draft,
    /// A file or a photo.
    File,
    /// A screen that the assistant made, such as the chores.
    Screen,
    Person,
    /// A conversation with the assistant.
    Chat,
    /// A conversation between people. After an `@` it can have one of its messages.
    Conversation,
    /// A post, or a note on the wall.
    Post,
    Weather,
    /// The devices of the house. The id is the one of a device.
    House,
    /// Where the files of the hub are, and the copies of everything. It has no id.
    Backups,
    /// Who can get a copy of what is private to somebody. It has no id.
    EmergencyAccess,
    /// People and businesses outside the home. It has no id.
    Contacts,
    /// An account at another service, such as a mailbox. The id is the one of a [`ConnectedAccount`].
    ///
    /// [`ConnectedAccount`]: crate::accounts::ConnectedAccount
    Account,
    /// A page of the wiki, such as `home/…` with its id. Without an id, it is the whole wiki.
    Wiki,
    /// Something that is missing in the hub. The id is the one of a [`FeatureRequest`](crate::features::FeatureRequest).
    FeatureRequest,
    /// Something to set up or to put right: `location`, `family`, `password`, `relay` or `web-address`.
    SetUp,
    /// Something that a later hub knows about.
    #[serde(other)]
    Other,
}

impl Thing {
    pub fn new(kind: ThingKind, id: impl ToString) -> Self {
        Self { kind, id: id.to_string() }
    }

    /// The id and what is after the `@`, if there is something: a day or a message.
    pub fn id_and_part(&self) -> (&str, Option<&str>) {
        self.id.split_once('@').map_or((&self.id, None), |(id, part)| (id, Some(part)))
    }

    /// Whether both are about the same. One that does not say which day or message it means is about all of them.
    pub fn is_same(&self, other: &Self) -> bool {
        let ((id, part), (other_id, other_part)) = (self.id_and_part(), other.id_and_part());
        self.kind == other.kind && id == other_id && (part.is_none() || other_part.is_none() || part == other_part)
    }
}

/// Something that can be done about a notice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Press {
    /// Such as `I'll do it`.
    pub label: String,
    pub does: Does,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    /// The part that noticed it takes care of it. What is in here means something to that part only.
    Touch(Value),
    /// Begins a message to somebody. They read it over and send it themselves.
    Write { to: Uuid, text: String },
    /// Asks the assistant for this.
    Ask(String),
}

/// Presses something that a notice offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PressNotice {
    pub id: String,
    /// What is in [`Does::Touch`]. Nothing for the other presses: then the hub only remembers that it was of use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<Value>,
}

/// What came of a press.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pressed {
    /// Such as `Leo's dentist is on your calendar`. Without it, there is nothing to say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// What takes it back, for [`TakeBack`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<Value>,
}

/// Takes back what a press did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeBack {
    pub id: String,
    pub with: Value,
}

/// Somebody does not want to see a notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveOff {
    pub id: String,
}

/// A sort of notice that somebody has had, and what they thought of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeKind {
    pub kind: String,
    /// The last one of them, as an example.
    pub example: String,
    /// Whether they want to hear of it.
    pub wanted: bool,
    pub waved_off: u32,
    pub pressed: u32,
}

/// Says whether somebody wants to hear of a sort of notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantNotices {
    pub kind: String,
    pub wanted: bool,
    /// Which notice made them say so. It is remembered as the example.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<String>,
}

/// The few that belong in front of everything else. They have to be in order already. What is only good to know is
/// there when nothing matters more, and then only one of them.
pub fn in_front(notices: &[Notice]) -> &[Notice] {
    let matter = notices.iter().take_while(|notice| notice.weight > Weight::Note).count();
    &notices[..matter.clamp(1, IN_FRONT).min(notices.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notices(weights: &[Weight]) -> Vec<Notice> {
        let notice = |weight: &Weight| Notice {
            id: "day:1".into(),
            kind: "nobody-free".into(),
            icon: "🦷".into(),
            title: "Nobody can take Leo to the dentist".into(),
            text: String::new(),
            weight: *weight,
            at: None,
            people: vec![],
            private: false,
            about: None,
            opens: None,
            presses: vec![],
        };
        weights.iter().map(notice).collect()
    }

    #[test]
    fn only_a_few_are_in_front() {
        use Weight::{Matters, Note, Urgent};
        assert_eq!(in_front(&[]).len(), 0);
        assert_eq!(in_front(&notices(&[Note, Note])).len(), 1);
        assert_eq!(in_front(&notices(&[Matters, Note, Note])).len(), 1);
        assert_eq!(in_front(&notices(&[Urgent, Matters, Matters, Matters, Note])).len(), IN_FRONT);
    }

    #[test]
    fn an_older_app_reads_what_it_does_not_know() {
        let thing: Thing = serde_json::from_str(r#"{ "kind": "planet", "id": "1" }"#).unwrap();
        assert_eq!(thing.kind, ThingKind::Other);
    }
}
