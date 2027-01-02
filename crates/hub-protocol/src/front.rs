//! What is on Home.
//!
//! Every part of the hub offers what it has: the weather, the next events, a photo. The assistant chooses what of it
//! somebody sees at a moment, in which order and how large, and without one a few plain rules do. Nothing has a place of
//! its own. People say what they always or never want to see there, see [`HomeWish`], and leave the rest to the hub.
//!
//! Anybody in the room can look at it, so nothing private is ever offered. Notes on the wall are there because people
//! write them for whoever comes by.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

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

    /// One of the widgets that a program brings. The id is the one of the program, and behind an `@` the one of the widget.
    pub fn of_widget(screen: Uuid, widget: &str) -> Self {
        Self::new(HomeKind::Screen, format!("{screen}@{widget}"))
    }

    /// The program that it belongs to, and which of its widgets it is. Without one, it is what the program says in a few
    /// words.
    pub fn widget(&self) -> Option<(Uuid, Option<&str>)> {
        if self.kind != HomeKind::Screen {
            return None;
        }
        let (screen, widget) = self.id.split_once('@').map_or((&*self.id, None), |(id, widget)| (id, Some(widget)));
        Some((screen.parse().ok()?, widget))
    }

    /// The page that it is a part of, by its key in [`customize`](crate::customize).
    pub fn page(&self) -> Option<Cow<'static, str>> {
        Some(match self.kind {
            HomeKind::Upcoming | HomeKind::Schedule => "calendar".into(),
            HomeKind::Weather => "weather".into(),
            HomeKind::House | HomeKind::Device | HomeKind::Electricity => "house".into(),
            HomeKind::Photo => "photos".into(),
            HomeKind::Wall => "posts".into(),
            HomeKind::Screen => format!("{SCREEN}{}", self.widget()?.0).into(),
            _ => return None,
        })
    }

    /// What a page has on Home, if it has anything there.
    pub fn of_page(key: &str) -> Option<Self> {
        if let Some(screen) = key.strip_prefix(SCREEN) {
            return Some(Self::new(HomeKind::Screen, screen));
        }
        let kinds = [HomeKind::Upcoming, HomeKind::Weather, HomeKind::House, HomeKind::Photo, HomeKind::Wall];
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
    /// The next events.
    Upcoming,
    /// Everyone's day as a line.
    Schedule,
    Weather,
    /// The devices in the house.
    House,
    /// One of these devices, by its id. It is only there for people who want to see it.
    Device,
    /// What electricity costs now and in the next hours. It is only there for people who want to see it.
    Electricity,
    /// What a screen of the assistant says in a few words, or one of the widgets that it brings, see
    /// [`HomeThing::widget`]. The id begins with the one of the screen.
    Screen,
    /// The notes on the wall.
    Wall,
    /// One of the family's best photos.
    Photo,
    /// What they chose for behind everything else, see [`Background`](crate::background::Background).
    Background,
    /// Something that a later hub knows about.
    #[serde(other)]
    Other,
}

/// How much room something has. How large that is depends on the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeSize {
    /// One tile: a number, or a picture and a few words.
    Small,
    /// Two tiles side by side, with more to read.
    Medium,
    /// Four tiles or more.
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
    /// What else there is, for whoever wants to say something about it.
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
    /// Why it is there, in one sentence for people.
    pub why: String,
    pub by: ChosenBy,
    /// It cannot wait until somebody comes back to Home.
    #[serde(default)]
    pub urgent: bool,
    /// What somebody said about it.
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

/// What somebody wants of one thing. Whatever they leave out is chosen for them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    /// Always when there is something to show, or never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show: Option<bool>,
    /// How large it is when it is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<HomeSize>,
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
    fn a_widget_belongs_to_the_page_of_its_program() {
        let program = Uuid::from_u128(7);
        let list = HomeThing::of_widget(program, "groceries@home");
        assert_eq!(list.widget(), Some((program, Some("groceries@home"))));
        assert_eq!(list.page().unwrap(), format!("{SCREEN}{program}"));
        assert_eq!(HomeThing::new(HomeKind::Screen, program).widget(), Some((program, None)));
        assert_eq!(HomeThing::from(HomeKind::Weather).widget(), None);
    }

    #[test]
    fn a_wish_says_only_what_somebody_decided() {
        let thing = HomeThing::from(HomeKind::Weather);
        let wish = HomeWish { thing, wish: Wish { show: Some(true), ..Wish::default() } };
        let said = serde_json::to_string(&wish).unwrap();
        assert_eq!(said, r#"{"thing":{"kind":"weather"},"show":true}"#);
        assert_eq!(serde_json::from_str::<HomeWish>(&said).unwrap(), wish);
    }
}
