//! How a home makes the app its own: which pages there are, what they are called, in which order they are, and what
//! programs add to them.
//!
//! The apps bring their pages along, and the hub says what this home, or one person, wants to be different about them. It
//! only ever says that in data, so nothing has to be built or installed again, and every app follows at once.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Audience;

/// A page that the apps bring along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltIn {
    /// The same in every app and in every version, because what a home has changed refers to it.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is for, for the AI.
    pub about: &'static str,
}

const fn page(id: &'static str, name: &'static str, about: &'static str) -> BuiltIn {
    BuiltIn { id, name, about }
}

/// Every page that a home can change. Settings are not among them: that is where people find their way back.
pub const PAGES: &[BuiltIn] = &[
    page("messages", "Messages", "chats between people, at home and in other homes"),
    page("posts", "Posts", "posts of the family and of friends"),
    page("assistant", "Assistant", "conversations and projects with you"),
    page("calendar", "Calendar", "all calendars and events"),
    page("mail", "Mail", "the mailboxes people have elsewhere"),
    page("map", "Map", "where people are who share it"),
    page("wiki", "Wiki", "facts about the family and the home, with sources"),
    page("weather", "Weather", "the forecast"),
    page("house", "Smart home", "lights, heating, locks and sensors"),
    page("photos", "Photos", "photos, videos and albums"),
    page("files", "Files", "folders and documents"),
    page("people", "People", "everyone at home, and the other homes that are connected"),
];

/// A place inside of a page where programs can add something about one thing, such as an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub id: &'static str,
    /// The kind of thing it is about, as it is in `entities`.
    pub kind: &'static str,
    /// Where people see it, for the AI.
    pub about: &'static str,
}

/// The page itself is such a place too, under its own id. What is added there stands beside it.
pub const SPOTS: &[Spot] = &[
    Spot {
        id: "calendar.event",
        kind: "event",
        about: "the details of an event. For one that repeats, day says which one it is",
    },
    Spot { id: "people.person", kind: "person", about: "the page of a person" },
];

pub fn built_in(id: &str) -> Option<&'static BuiltIn> {
    PAGES.iter().find(|page| page.id == id)
}

pub fn spot(id: &str) -> Option<&'static Spot> {
    SPOTS.iter().find(|spot| spot.id == id)
}

/// The page that a place is in. That is the place itself if it is a whole page.
pub fn page_of(spot: &str) -> &str {
    spot.split_once('.').map_or(spot, |(page, _)| page)
}

/// Whether a program can add something there.
pub fn is_spot(id: &str) -> bool {
    built_in(id).is_some() || spot(id).is_some()
}

/// The usual order of the pages: what a family uses every day comes first. The empty one is where those go that programs
/// make, and the settings are always the last.
const USUAL: [&str; 13] = [
    "messages",
    "calendar",
    "photos",
    "files",
    "posts",
    "mail",
    "",
    "people",
    "map",
    "weather",
    "wiki",
    "house",
    "assistant",
];

/// The key of the settings. Only their place can be changed.
pub const SETTINGS: &str = "settings";

/// What the key of a page begins with that a program makes. Its id follows.
pub const SCREEN: &str = "screen:";

/// What is different from how the apps come. Whatever is not in here is as usual.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    /// Forgets everything before it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
    /// By the key of the page: its id, or [`SCREEN`] with the id of the program.
    pub pages: BTreeMap<String, PageChange>,
    /// The keys of pages in the order that somebody wants. What is not in here comes after them, as it was before, but
    /// not after the settings if these are the last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// An empty one gives it its usual name back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The name of an icon in `hub-icons`, or empty for the usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl Arrangement {
    /// Puts something newer on top. What it does not mention stays.
    pub fn then(&mut self, newer: Self) {
        if newer.reset {
            *self = Self::default();
        }
        for (key, change) in newer.pages {
            let page = self.pages.entry(key).or_default();
            page.hidden = change.hidden.or(page.hidden);
            page.name = change.name.or(page.name.take());
            page.icon = change.icon.or(page.icon.take());
        }
        let before = std::mem::replace(&mut self.order, newer.order);
        let others: Vec<String> = before.into_iter().filter(|key| !self.order.contains(key)).collect();
        // Whoever puts the settings at the end wants them to stay there.
        let many = self.order.len();
        let at = if many > 1 && self.order[many - 1] == SETTINGS { many - 1 } else { many };
        self.order.splice(at..at, others);
    }

    /// The keys of the pages that nobody wants to see.
    pub fn hidden(&self) -> impl Iterator<Item = &str> {
        self.pages.iter().filter(|(_, page)| page.hidden.unwrap_or_default()).map(|(key, _)| key.as_str())
    }

    pub fn is_hidden(&self, key: &str) -> bool {
        self.pages.get(key).and_then(|page| page.hidden).unwrap_or_default()
    }

    /// What people here call it, if not by its usual name.
    pub fn name(&self, key: &str) -> Option<&str> {
        self.pages.get(key)?.name.as_deref().filter(|name| !name.is_empty())
    }

    pub fn icon(&self, key: &str) -> Option<&str> {
        self.pages.get(key)?.icon.as_deref().filter(|icon| !icon.is_empty())
    }

    /// Where a page is among the others. Whatever has the least comes first.
    pub fn place(&self, key: &str) -> impl Ord + use<> {
        let at = self.order.iter().position(|other| other == key);
        // A page that is new comes before the settings, if nobody put something behind these.
        let is_last = key == SETTINGS && at.is_none_or(|at| at + 1 == self.order.len());
        let usual = || {
            let at = |key| USUAL.iter().position(|other| *other == key);
            at(key).or(at("")).unwrap_or_default()
        };
        match at {
            _ if is_last => (2, 0),
            Some(at) => (0, at),
            None => (1, usual()),
        }
    }
}

/// Changes the pages for everyone or for one person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Customize {
    /// Only administrators can do that. Everyone can still choose otherwise for themselves.
    #[serde(default)]
    pub for_everyone: bool,
    #[serde(flatten)]
    pub changes: Arrangement,
    /// What it does, in a few words. Made from the changes if it is left out.
    #[serde(default)]
    pub why: Option<String>,
}

/// A page as somebody sees it in the apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArrangedPage {
    pub key: String,
    pub name: String,
    pub about: String,
    /// The program that makes it, if it is not one of ours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Uuid>,
    pub hidden: bool,
}

/// Something that was changed about the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Customization {
    pub id: Uuid,
    /// The program that changed, if it was one.
    #[serde(default)]
    pub screen: Option<Uuid>,
    /// What it is about, such as the name of a page.
    pub title: String,
    pub why: String,
    /// For whom the app is different now.
    pub audience: Audience,
    /// Whoever wanted it. Nobody if the hub did it automatically.
    #[serde(default)]
    pub by: Option<Uuid>,
    /// Whether the AI did it for them.
    #[serde(default)]
    pub by_assistant: bool,
    pub at: Timestamp,
    pub state: CustomizationState,
    /// Whether it turned out not to work. The hub undoes it automatically then, if there is something to go back to.
    #[serde(default)]
    pub broken: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomizationState {
    /// It counts, and can be undone.
    Active,
    /// Somebody has undone it, and can do it again.
    Undone,
    /// Something newer took its place.
    Replaced,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Arrangement {
        serde_json::from_str(text).unwrap()
    }

    fn sorted(all: &Arrangement, keys: &str) -> String {
        let mut keys: Vec<&str> = keys.split(' ').collect();
        keys.sort_by_key(|key| all.place(key));
        keys.join(" ")
    }

    #[test]
    fn pages_have_a_usual_order_and_a_wanted_one() {
        const ALL: &str = "assistant screen:1 calendar mail messages settings";
        let mut now = Arrangement::default();
        assert_eq!(sorted(&now, ALL), "messages calendar mail screen:1 assistant settings");
        now.then(read(r#"{"order":["mail","gone","calendar"]}"#));
        assert_eq!(sorted(&now, ALL), "mail calendar messages screen:1 assistant settings");
        // Only what somebody mentions changes its place.
        now.then(read(r#"{"order":["screen:1"]}"#));
        assert_eq!(sorted(&now, ALL), "screen:1 mail calendar messages assistant settings");
        // What comes later goes before the settings, unless somebody put these somewhere else.
        now.then(read(r#"{"order":["mail","calendar","messages","assistant","screen:1","settings"]}"#));
        assert_eq!(sorted(&now, &format!("map {ALL}")), "mail calendar messages assistant screen:1 map settings");
        now.then(read(r#"{"order":["settings","mail"]}"#));
        assert_eq!(sorted(&now, ALL), "settings mail calendar messages assistant screen:1");
    }

    #[test]
    fn what_is_newer_counts_and_the_rest_stays() {
        let mut home = read(r#"{"pages":{"posts":{"hidden":true,"name":"Blog"}},"order":["photos"]}"#);
        home.then(read(r#"{"pages":{"posts":{"hidden":false},"photos":{"icon":"camera"}}}"#));
        assert!(!home.is_hidden("posts") && !home.is_hidden("calendar"));
        assert_eq!(home.pages["posts"].name.as_deref(), Some("Blog"));
        assert_eq!(home.pages["photos"].icon.as_deref(), Some("camera"));
        assert_eq!(home.order, ["photos"]);
        home.then(read(r#"{"reset":true,"pages":{"mail":{"name":""}}}"#));
        assert!(home.name("posts").is_none() && home.name("mail").is_none() && home.order.is_empty());
    }
}
