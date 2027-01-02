use hub_notice::{Answer, Asked};
use hub_protocol::{
    front::{HomeKind, HomeSize, HomeThing},
    notices::Thing,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A part of the hub that has something for Home.
pub trait Offers: Send + Sync + 'static {
    /// Never changes and is never shown. For the log.
    fn name(&self) -> &'static str;

    /// What it has right now for one person. Anybody in the room can look at Home, so it has to leave out what is
    /// private, also in [`Offer::facts`] and [`Offer::why`]. It is asked again at every change, so it should be quick,
    /// and it never asks a model.
    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>>;
}

/// Something that could be on Home.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub thing: HomeThing,
    /// What sort of thing it is, when that is not the thing itself. Two notices about two late chores are of one sort,
    /// so what was chosen for the first is right for the second.
    pub sort: Option<String>,
    /// What people call it, such as `Weather`.
    pub name: String,
    /// What it says now, for the assistant.
    pub facts: String,
    /// Why it is worth a look now, in one sentence for people.
    pub why: String,
    pub worth: Worth,
    /// What somebody knows who has read it. Nobody has to read the same twice, see [`say_once`](crate::choose::say_once).
    pub tells: Vec<Thing>,
    /// Another offer tells all of that already.
    pub is_told: bool,
    /// The sizes it can have. Plain rules take the first one.
    pub sizes: &'static [HomeSize],
    /// When this person chose it elsewhere, such as a photo in the album. They expect to see
    /// it, so it is always there, until they decide something else.
    pub chosen_at: Option<Timestamp>,
    /// It is one of so many that it would only get in the way of whoever hasn't asked for it, such as a single lamp.
    /// Nobody else hears about it, and neither does the assistant.
    pub is_only_wanted: bool,
}

impl Offer {
    pub fn new(thing: impl Into<HomeThing>, name: impl Into<String>, sizes: &'static [HomeSize]) -> Self {
        Self {
            thing: thing.into(),
            sort: None,
            name: name.into(),
            facts: String::new(),
            why: String::new(),
            worth: Worth::Usual,
            tells: Vec::new(),
            is_told: false,
            sizes,
            chosen_at: None,
            is_only_wanted: false,
        }
    }

    /// Leaves it out for everybody who hasn't said that they always want to see it.
    pub fn only_wanted(mut self) -> Self {
        self.is_only_wanted = true;
        self
    }

    pub fn facts(mut self, facts: impl Into<String>) -> Self {
        self.facts = facts.into();
        self
    }

    pub fn worth(mut self, worth: Worth, why: impl Into<String>) -> Self {
        (self.worth, self.why) = (worth, why.into());
        self
    }

    pub fn tells(mut self, things: impl IntoIterator<Item = Thing>) -> Self {
        self.tells.extend(things);
        self
    }

    pub fn sort(mut self, sort: impl Into<String>) -> Self {
        self.sort = Some(sort.into());
        self
    }

    pub fn chosen_at(mut self, at: Option<Timestamp>) -> Self {
        self.chosen_at = at;
        self
    }

    /// The same for everything that a choice also fits.
    pub fn key(&self) -> String {
        match &self.sort {
            Some(sort) => sort.clone(),
            None => key(&self.thing),
        }
    }

    /// Whether it belongs behind everything else.
    pub(crate) fn is_behind(&self) -> bool {
        self.sizes.first() == Some(&HomeSize::Background)
    }
}

/// How a thing is written down, such as `weather` or `screen:…`.
pub(crate) fn key(thing: &HomeThing) -> String {
    let kind = kind_name(thing.kind);
    if thing.id.is_empty() { kind.into() } else { format!("{kind}:{}", thing.id) }
}

pub(crate) fn kind_name(kind: HomeKind) -> &'static str {
    match kind {
        HomeKind::Day => "day",
        HomeKind::Notice => "notice",
        HomeKind::Upcoming => "upcoming",
        HomeKind::Schedule => "schedule",
        HomeKind::Weather => "weather",
        HomeKind::House => "house",
        HomeKind::Device => "device",
        HomeKind::Electricity => "electricity",
        HomeKind::Screen => "screen",
        HomeKind::Wall => "wall",
        HomeKind::Photo => "photo",
        HomeKind::Background => "background",
        HomeKind::Other => "other",
    }
}

/// How much it is worth to look at now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Worth {
    /// There is nothing to see in it, or nobody needs to know.
    Little,
    /// As on most days.
    Usual,
    /// It says something that is good to know today.
    Useful,
    /// Something goes wrong for somebody who does not see it.
    Matters,
    /// And that soon. It is always there, whatever was chosen.
    Urgent,
    /// Somebody may get hurt, or the house damaged. It is above everything else.
    Danger,
}

impl Worth {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Little => "little to see",
            Self::Usual => "as usual",
            Self::Useful => "useful today",
            Self::Matters => "matters",
            Self::Urgent => "urgent",
            Self::Danger => "danger, and it is always there",
        }
    }
}

/// Asks a small model for somebody: the account, the person, what it is told, and the facts. None without an AI, or when
/// it has no answer.
pub type Ask =
    dyn Fn(Uuid, Uuid, &'static str, String) -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync;
