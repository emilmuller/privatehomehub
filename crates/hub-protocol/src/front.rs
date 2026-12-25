//! What is on Home.
//!
//! Every part of the hub offers what it has: the weather, the next events, a photo. The assistant chooses what of it
//! somebody sees at a moment, in which order and how large, and without one a few plain rules do. Nothing has a place of
//! its own. What somebody decides by hand always counts more, see [`HomeWish`].
//!
//! Anybody in the room can look at it, so nothing private is ever offered.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::customize::SCREEN;

/// What changes when something else was chosen for Home. What is on it has topics of its own.
pub const HOME_PAGE: &str = "home_pages";

/// Something that can be on Home.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HomeThing {
    pub kind: HomeKind,
    /// Which one, for kinds that there are several of, such as the id of a screen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

impl HomeThing {
    pub fn new(kind: HomeKind, id: impl ToString) -> Self {
        Self { kind, id: id.to_string() }
    }

    /// The page that it is a part of, by its key in [`customize`](crate::customize).
    pub fn page(&self) -> Option<Cow<'static, str>> {
        Some(match self.kind {
            HomeKind::Upcoming | HomeKind::Schedule => "calendar".into(),
            HomeKind::Weather => "weather".into(),
            HomeKind::House => "house".into(),
            HomeKind::Photo => "photos".into(),
            HomeKind::Screen => format!("{SCREEN}{}", self.id).into(),
            _ => return None,
        })
    }

    /// What a page has on Home, if it has anything there.
    pub fn of_page(key: &str) -> Option<Self> {
        if let Some(screen) = key.strip_prefix(SCREEN) {
            return Some(Self::new(HomeKind::Screen, screen));
        }
        let kinds = [HomeKind::Upcoming, HomeKind::Weather, HomeKind::House, HomeKind::Photo];
        kinds.into_iter().map(Self::from).find(|thing| thing.page().is_some_and(|page| page == key))
    }
}

impl From<HomeKind> for HomeThing {
    fn from(kind: HomeKind) -> Self {
        Self { kind, id: String::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeKind {
    /// A welcome, and the day in a sentence.
    Day,
    /// What somebody should do something about. The id is the one of the notice.
    Notice,
    /// That there is something private to look at, but not what.
    Private,
    /// The next events.
    Upcoming,
    /// Everyone's day as a line.
    Schedule,
    Weather,
    /// The devices in the house.
    House,
    /// What a screen of the assistant says in a few words. The id is the one of the screen.
    Screen,
    /// One of the family's best photos.
    Photo,
    /// The scene of the theme that somebody chose.
    Theme,
    /// Something that is left to set up: `location` or `family`.
    SetUp,
    /// Something that a later hub knows about.
    #[serde(other)]
    Other,
}

/// How much room something has. How large that is depends on the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeSize {
    /// One tile: a number, or a picture and two lines.
    Small,
    /// Two tiles or more, with more to read.
    Medium,
    /// Half of the page.
    Large,
    /// Behind everything else.
    Background,
}

impl HomeSize {
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::Background];
}

/// Home for one person at one moment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomePage {
    /// The most important first.
    pub things: Vec<HomePlaced>,
    /// What else there is, for whoever wants to choose by hand.
    pub others: Vec<HomeOther>,
    /// Whether it follows what is going on. Otherwise it stays as it is, except for what is urgent.
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomePlaced {
    pub thing: HomeThing,
    /// What people call it, such as `Weather`.
    pub name: String,
    pub size: HomeSize,
    /// The sizes it can have.
    pub sizes: Vec<HomeSize>,
    /// Why it is there, in one sentence for people.
    pub why: String,
    pub by: ChosenBy,
    /// It cannot wait until somebody comes back to Home.
    #[serde(default)]
    pub urgent: bool,
    /// What somebody said about it by hand.
    #[serde(default)]
    pub wish: Wish,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeOther {
    pub thing: HomeThing,
    pub name: String,
    /// Why it is not there, in one sentence for people.
    #[serde(default)]
    pub why: String,
    /// It is there for a while only, such as a notice, so there is nothing to decide about it for good.
    #[serde(default)]
    pub passing: bool,
    #[serde(default)]
    pub wish: Wish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChosenBy {
    Person,
    Assistant,
    /// Plain rules, because there is no assistant, or it has not answered yet.
    Rules,
}

/// What somebody wants of one thing. Whatever is left out is chosen for them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    /// Always when there is something to show, or never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<HomeSize>,
    /// How many are before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<u32>,
}

impl Wish {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Says what somebody wants of a thing on Home, in the place of what they said before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeWish {
    pub thing: HomeThing,
    #[serde(flatten)]
    pub wish: Wish,
}

/// Says whether Home follows what is going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeAutomatic {
    pub automatic: bool,
}

/// Somebody opened something, wherever they did so. That tells what is of use to them at this time of the day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeOpened {
    pub thing: HomeThing,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_app_reads_what_it_does_not_know() {
        let thing: HomeThing = serde_json::from_str(r#"{ "kind": "hologram" }"#).unwrap();
        assert_eq!(thing.kind, HomeKind::Other);
    }

    #[test]
    fn a_wish_says_only_what_somebody_decided() {
        let thing = HomeThing::from(HomeKind::Weather);
        let wish = HomeWish { thing, wish: Wish { show: Some(true), ..Default::default() } };
        let said = serde_json::to_string(&wish).unwrap();
        assert_eq!(said, r#"{"thing":{"kind":"weather"},"show":true}"#);
        assert_eq!(serde_json::from_str::<HomeWish>(&said).unwrap(), wish);
    }
}
