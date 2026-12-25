//! How a home makes the app its own: which pages there are, what they are called, which ones are pinned to Home, and what
//! programs add to them.
//!
//! The apps bring their pages along, and the hub says what this home, or one person, wants to be different about them. It
//! only ever says that in data, so nothing has to be built or installed again, and every app follows at once.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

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
    page("paperwork", "Paperwork", "letters and invoices, and what follows from them"),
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

/// What is pinned to Home as long as nobody has chosen: what a family uses every day.
pub const PINNED: [&str; 6] = ["messages", "calendar", "photos", "files", "posts", "assistant"];

/// The key of the settings, which can be pinned to Home as well. Nothing else about them can be changed.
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
    /// The keys of what is pinned to Home, in their order. What is pinned and not in here comes after it. Everywhere else
    /// pages are listed by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Whether it is pinned to Home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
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
            page.pinned = change.pinned.or(page.pinned);
            page.name = change.name.or(page.name.take());
            page.icon = change.icon.or(page.icon.take());
        }
        self.order = newer.order.or(self.order.take());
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

    pub fn is_pinned(&self, key: &str) -> bool {
        self.pages.get(key).and_then(|page| page.pinned).unwrap_or_else(|| PINNED.contains(&key))
    }

    /// The keys of everything that is pinned to Home, in their order. Some of it may be hidden, or gone by now.
    pub fn pinned(&self) -> Vec<&str> {
        let order = self.order.iter().flatten().map(String::as_str);
        let others = PINNED.iter().copied().chain(self.pages.keys().map(String::as_str));
        let mut all = Vec::new();
        for key in order.chain(others) {
            if self.is_pinned(key) && !all.contains(&key) {
                all.push(key);
            }
        }
        all
    }

    /// The least that has to change so that exactly these are pinned to Home, in this order.
    ///
    /// Each pin is on its own in there, so that undoing one of them leaves the others alone.
    pub fn pinning(&self, wanted: &[String]) -> Self {
        let mut changes = Self::default();
        let mut turn = |key: &str, pinned| {
            changes.pages.insert(key.to_owned(), PageChange { pinned: Some(pinned), ..Default::default() });
        };
        wanted.iter().filter(|key| !self.is_pinned(key)).for_each(|key| turn(key, true));
        self.pinned()
            .into_iter()
            .filter(|key| wanted.iter().all(|wanted| wanted != key))
            .for_each(|key| turn(key, false));
        let mut after = self.clone();
        after.then(changes.clone());
        if after.pinned() != wanted {
            changes.order = Some(wanted.to_vec());
        }
        changes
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
    pub pinned: bool,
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
    pub for_everyone: bool,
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

    fn keys(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|&key| key.to_owned()).collect()
    }

    #[test]
    fn what_is_pinned_stands_in_its_order() {
        assert_eq!(Arrangement::default().pinned(), PINNED);
        let mine = read(
            r#"{"pages":{"files":{"pinned":false},"mail":{"pinned":true},"map":{"pinned":true}},"order":["posts","gone","map","posts","files"]}"#,
        );
        assert_eq!(mine.pinned(), ["posts", "map", "messages", "calendar", "photos", "assistant", "mail"]);
    }

    #[test]
    fn undoing_one_pin_leaves_the_others_alone() {
        let mut now = Arrangement::default();
        let mail = now.pinning(&keys(&["messages", "calendar", "photos", "files", "posts", "assistant", "mail"]));
        assert_eq!(mail, read(r#"{"pages":{"mail":{"pinned":true}}}"#));
        now.then(mail);
        let wanted = keys(&["map", "messages", "calendar", "photos", "files", "assistant", "mail"]);
        let more = now.pinning(&wanted);
        now.then(more.clone());
        assert_eq!(now.pinned(), wanted);
        assert_eq!(now.pinning(&wanted), Arrangement::default());

        let mut without_mail = Arrangement::default();
        without_mail.then(more);
        assert_eq!(without_mail.pinned(), ["map", "messages", "calendar", "photos", "files", "assistant"]);

        // Back at its old place, because taking something out says nothing about the order.
        let gone = now.pinning(&keys(&["messages", "calendar", "photos", "files", "assistant", "mail"]));
        assert_eq!(gone, read(r#"{"pages":{"map":{"pinned":false}}}"#));
    }

    #[test]
    fn what_is_newer_counts_and_the_rest_stays() {
        let mut home = read(r#"{"pages":{"posts":{"hidden":true,"name":"Blog"}},"order":["photos"]}"#);
        home.then(read(r#"{"pages":{"posts":{"hidden":false},"photos":{"icon":"camera"}}}"#));
        assert!(!home.is_hidden("posts") && !home.is_hidden("calendar"));
        assert_eq!(home.pages["posts"].name.as_deref(), Some("Blog"));
        assert_eq!(home.pages["photos"].icon.as_deref(), Some("camera"));
        assert_eq!(home.order, Some(vec!["photos".into()]));
        home.then(read(r#"{"reset":true,"pages":{"mail":{"name":""}}}"#));
        assert!(home.name("posts").is_none() && home.name("mail").is_none() && home.order.is_none());
    }
}
