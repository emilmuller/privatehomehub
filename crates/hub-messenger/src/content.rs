//! What people send each other. Only the devices in a chat ever see it in this form.

use hub_protocol::{
    Bytes, Extra, HubKey,
    ai::{AiChoice, ChatAnswer},
    known::all_known,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{identity::Address, state::Member, whereabouts::Share};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text(Text),
    /// What the AI answered, with everything it showed on the way.
    Reply {
        /// The message this one answers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answers: Option<Uuid>,
        reply: ChatAnswer,
    },
    /// Replaces the text of one's own earlier message.
    Edit {
        message: Uuid,
        text: String,
    },
    /// Removes one's own earlier message for everybody.
    TakeBack {
        message: Uuid,
    },
    /// One reaction per person and message. `None` takes it away.
    React {
        message: Uuid,
        emoji: Option<String>,
    },
    /// What somebody chooses in a [`Poll`], by the places of the options. It replaces what they chose before, and with none
    /// they take their vote away.
    Vote {
        message: Uuid,
        options: Vec<usize>,
        /// Always empty: apps that do not know polls show nothing for each vote.
        #[serde(default)]
        text: String,
    },
    /// Begins to share where this person is. The id of the letter becomes the id of the share.
    Location(Share),
    /// The same share with another key, for other people or because somebody left. Whoever has not heard of the share
    /// yet begins to follow it here.
    LocationAgain {
        share: Uuid,
        with: Share,
    },
    /// Goes on for a longer or shorter time.
    LocationUntil {
        share: Uuid,
        until: Option<Timestamp>,
    },
    /// Whether the AI of the home may know it too, from now on.
    LocationForAi {
        share: Uuid,
        with_ai: bool,
    },
    /// Stops sharing before the time is up.
    LocationEnds {
        share: Uuid,
    },
    /// A call that is over. The device that called says so.
    Call {
        video: bool,
        end: CallEnd,
    },
    /// The AI keeps something that was said here. Only its own word counts for that.
    Kept {
        /// The one that everybody sees it with.
        message: Uuid,
        memo: Uuid,
        text: String,
    },
    /// Takes that back. Whoever is in the chat may do so.
    Forget {
        memo: Uuid,
    },
    /// What is said in a voice message, as an AI has written it down for everybody. Only its own word counts for that.
    Heard {
        message: Uuid,
        /// One of the files of the message.
        file: Uuid,
        /// Empty if nobody says anything in it.
        text: String,
    },
    /// Which models an AI uses in this chat from now on. It says so before others than so far read anything there. Only its
    /// own word counts for that.
    AiModels(AiModels),
    /// Asks the others to take this person out of the chat, because nobody can do that to themselves.
    Leave,
    /// From a newer app, or from somebody's own version. Whoever sends something that is not in the list above says in a
    /// field `text` what it is, for everybody who has to do without the rest, or leaves that empty if there is nothing to
    /// see.
    #[serde(untagged)]
    Unknown(Value),
}

impl Content {
    /// Reads what somebody said. If there is more in it than this version knows, the second one is all of it.
    pub(crate) fn read(data: &[u8]) -> (Self, Option<Value>) {
        let Ok(all) = serde_json::from_slice::<Value>(data) else { return (Self::Unknown(Value::Null), None) };
        let content = Self::deserialize(&all).unwrap_or_else(|_| Self::Unknown(all.clone()));
        let is_all = serde_json::to_value(&content).is_ok_and(|known| known == all);
        (content, (!is_all).then_some(all))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CallEnd {
    Talked {
        seconds: u32,
    },
    /// Nobody answered.
    Missed,
    Declined,
    /// Somebody answered, but the devices could not reach each other.
    #[serde(other)]
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The message this one answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Attachment>,
    /// Something that not every app knows, such as a poll.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "all_known")]
    pub extras: Vec<Extra>,
}

impl Text {
    /// A question to everybody in the chat, with what they can choose.
    pub fn poll(question: String, poll: &Poll) -> Self {
        let options = poll.options.iter().map(|option| format!("\n• {option}")).collect::<String>();
        let data = serde_json::to_value(poll).expect("a poll is only words");
        let extra = Extra { name: POLL.into(), text: format!("Poll{options}"), data };
        Self { text: question, extras: vec![extra], ..Self::default() }
    }
}

/// What a [`Poll`] is called among the extras of a message.
pub const POLL: &str = "poll";
/// So many options one has at most.
pub const MOST_OPTIONS: usize = 12;
/// So long an option is at most, in letters.
pub const LONGEST_OPTION: usize = 100;

/// What people can choose, in a message that asks them something. The question is the text of the message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    pub options: Vec<String>,
    /// Whether everybody can choose more than one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub several: bool,
}

impl Poll {
    /// The one in an extra of a message, unless somebody sent nonsense. It is the text of the extra that people read then.
    pub fn read(extra: &Extra) -> Option<Self> {
        let poll = Self::deserialize(&extra.data).ok().filter(|_| extra.name == POLL)?;
        let is_fine = |option: &String| !option.trim().is_empty() && option.chars().count() <= LONGEST_OPTION;
        ((2..=MOST_OPTIONS).contains(&poll.options.len()) && poll.options.iter().all(is_fine)).then_some(poll)
    }
}

impl From<&str> for Content {
    fn from(text: &str) -> Self {
        Self::Text(Text { text: text.into(), ..Text::default() })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiModels {
    /// The one that writes what the AI says.
    pub model: AiChoice,
    /// Who runs those that may read what is said in the chat, such as `Claude`. Empty if all of them run at the home of the AI.
    #[serde(default)]
    pub sends_to: Vec<String>,
    /// Who has chosen it for this chat. None if the home of the AI has changed something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Address>,
    /// The same in words, for apps that do not know this.
    pub text: String,
}

/// A file that goes with a message. The hub keeps it sealed, and the key is only here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// Where the hub keeps it.
    pub id: Uuid,
    pub key: Bytes,
    pub name: String,
    /// Such as `image/jpeg`.
    pub media: String,
    /// In bytes.
    pub size: u64,
    /// Width and height of a picture or video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<(u32, u32)>,
    /// A few bytes that look like the picture, very blurred, to show until it is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glimpse: Option<Bytes>,
    /// What a video looks like, or a smaller picture when this one is so large that it would take a while to come.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Preview>,
    /// How long a video or a voice message is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// How loud a voice message is over time, a byte for each part of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waves: Option<Bytes>,
}

/// A JPEG that the hub keeps like the file itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub id: Uuid,
    pub key: Bytes,
}

impl Attachment {
    pub fn is_picture(&self) -> bool {
        self.shape.is_some() && self.media.starts_with("image/")
    }

    /// Whether this is a video that can show what is in it.
    pub fn is_video(&self) -> bool {
        self.shape.is_some() && self.preview.is_some() && self.media.starts_with("video/")
    }

    /// Whether somebody said this, here or in another app.
    pub fn is_voice(&self) -> bool {
        self.waves.is_some() || self.name.to_lowercase().ends_with(".opus")
    }
}

/// An AI as it was at the time, for when it is not in the chat any more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMark {
    pub address: Address,
    pub name: String,
    /// What its home is called.
    pub home: String,
}

impl From<&Member> for AiMark {
    fn from(ai: &Member) -> Self {
        Self { address: ai.address, name: ai.name.clone(), home: ai.home.clone() }
    }
}

/// Something that happened to the chat itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Renamed {
        title: String,
    },
    /// The group has another photo or emoji.
    PictureChanged,
    PictureRemoved,
    Added {
        who: Address,
        name: String,
    },
    Removed {
        who: Address,
        name: String,
    },
    /// The AI of a home came in, after every other home had agreed if `asked` is set.
    AiCame {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ai: Option<AiMark>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        asked: bool,
    },
    AiWent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ai: Option<AiMark>,
        /// Nobody sent it away. It went with the last person of its home.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        left: bool,
    },
    /// Somebody wants the AI of this home in the chat, and the other homes have to agree.
    AiAsked {
        home: HubKey,
        name: String,
    },
    /// Somebody did not agree.
    AiDeclined {
        home: HubKey,
        name: String,
        /// They had wanted it before, or somebody else of their home had.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        withdrawn: bool,
    },
    /// People without an account can join calls with a link from now on.
    LinkCreated,
    LinkTurnedOff,
    /// Somebody chose a new password after forgetting the old one, or somebody else pretends to be them. Comparing the
    /// safety number tells which.
    NewKeys {
        who: Address,
        name: String,
    },
    /// Somebody changed the chat who may not, which only an app can do that is not like this one.
    NotAllowed {
        who: Address,
        name: String,
    },
    /// From a newer app.
    #[serde(untagged)]
    Unknown(Value),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Said(Content),
    Happened(Vec<Event>),
    /// A letter this device could not open.
    Unreadable,
    /// Another device of this person is newer.
    #[serde(untagged)]
    Unknown(Value),
}

/// One letter after it was opened, as a device remembers it and as it lies in the archive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub chat: Uuid,
    pub letter: Uuid,
    pub number: i64,
    pub at: Timestamp,
    pub from: Address,
    pub what: What,
    /// All of what was said, if this version does not know everything in it. Another device of this person may know it
    /// already, and this one will when it is newer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<Value>,
    /// Said before, to a hub that has lost it since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

impl Item {
    /// As it is for this version, after an older one put it away.
    pub(crate) fn read_again(mut self) -> Self {
        let unread = match &self.what {
            What::Said(Content::Unknown(all)) => Some(all),
            What::Said(_) => self.exact.as_ref(),
            _ => None,
        };
        if let Some(all) = unread {
            let (content, exact) = Content::read(all.to_string().as_bytes());
            (self.what, self.exact) = (What::Said(content), exact);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json, to_value};

    use super::*;

    #[test]
    fn what_a_newer_app_said_stays_whole() {
        for newer in [json!({ "type": "poll", "options": ["Pizza", "Fish"] }), json!({ "type": "text", "text": 5 })] {
            let content: Content = from_value(newer.clone()).unwrap();
            assert_eq!(content, Content::Unknown(newer.clone()));
            assert_eq!(to_value(&content).unwrap(), newer);
            assert_eq!(to_value(What::Said(content)).unwrap(), json!({ "said": newer }));
        }
        let known = json!({ "said": { "type": "text", "text": "Hi" } });
        assert_eq!(from_value::<What>(known).unwrap(), What::Said("Hi".into()));
        let events = json!({ "happened": [{ "type": "ai_came" }, { "type": "painted", "color": "red" }] });
        let what: What = from_value(events.clone()).unwrap();
        assert!(matches!(&what, What::Happened(all) if all[0] == Event::AiCame { ai: None, asked: false }));
        assert_eq!(to_value(&what).unwrap(), events);
        let newer = json!({ "drawn": { "by": "Leo" } });
        assert_eq!(from_value::<What>(newer.clone()).unwrap(), What::Unknown(newer));
    }

    #[test]
    fn what_is_put_away_can_be_read_again() {
        let read = |said: &Value| Content::read(said.to_string().as_bytes());
        assert_eq!(read(&json!({ "type": "text", "text": "Hi" })), ("Hi".into(), None));

        // An older version knows only some of it and keeps the rest for the next one.
        let said = json!({ "type": "text", "text": "Hi", "mood": "good", "extras": [
            { "name": "io.github.anna.polls", "text": "Poll: pizza or fish?", "since": 3 },
        ] });
        let (content, exact) = read(&said);
        assert!(matches!(&content, Content::Text(text) if text.extras[0].text == "Poll: pizza or fish?"));
        assert_eq!(exact.as_ref(), Some(&said));
        let from = Address { home: HubKey([1; 32]), account: Uuid::new_v4() };
        let (chat, letter, at) = (Uuid::new_v4(), Uuid::new_v4(), Timestamp::now());
        let item = Item { chat, letter, number: 1, at, from, what: What::Said(content), exact, again: false };
        let archived: Item = from_value(to_value(&item).unwrap()).unwrap();
        assert_eq!(archived.read_again(), item);

        // What nobody knew at the time.
        let hi = json!({ "type": "text", "text": "Hi" });
        let older = Item { what: What::Said(Content::Unknown(hi)), exact: None, ..item };
        assert_eq!(older.read_again().what, What::Said("Hi".into()));
        assert_eq!(Content::read(b"\xff"), (Content::Unknown(Value::Null), None));
    }
}
