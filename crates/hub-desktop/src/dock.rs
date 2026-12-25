//! Everything there is to open, and what of it is pinned to Home.
//!
//! [`all`] lists every feature and every screen that the AI made, from the first day on, the way this home arranged them.
//! [`pinned`] are the ones in the menu on Home, which everybody chooses for themselves. The others are behind "More"
//! there. That is a part of how the pages are arranged, so the hub keeps it, and it is the same on all of their
//! computers. Whatever changes it, on Home or in the settings, says so with [`To`].

use gpui_kit::{App, SharedString};
use hub_app::{Badges, Create, arrange, arrangement, own_section};
use hub_client::protocol::customize::Arrangement;
use hub_ui::Icon;

use crate::sections::{Is, Place, all_places, creates};

/// Something to open.
#[derive(Clone)]
pub struct Entry {
    /// What [`desk::open`](crate::desk::open) takes.
    pub key: SharedString,
    pub name: SharedString,
    /// What it is for, in a few words.
    pub about: SharedString,
    pub icon: Icon,
    /// How many new things are in it.
    pub waiting: usize,
    /// How to make something new in it, with the section that does.
    pub create: Option<(&'static str, Create)>,
    /// Whether it can have a window more. What is a part of something else can't.
    pub is_whole: bool,
    /// Whether a window shows it.
    pub is_open: bool,
}

impl Entry {
    fn of(place: Place, cx: &mut App) -> Self {
        let section = place.section();
        Self {
            waiting: section.map_or(0, |section| Badges::of(section.id, cx)),
            create: section.and_then(|section| Some((section.id, creates(section, cx)?))),
            is_whole: match place.is {
                Is::Ours(section) => section.within.is_none(),
                Is::Screen(_) => true,
                Is::Settings => false,
            },
            is_open: own_section(&place.key, cx),
            key: place.key,
            name: place.name,
            about: place.about,
            icon: place.icon,
        }
    }
}

/// Everything that is not hidden, by name, and the settings last.
pub fn all(cx: &mut App) -> Vec<Entry> {
    let places = all_places(cx).into_iter().filter(|place| !place.is_hidden);
    places.map(|place| Entry::of(place, cx)).collect()
}

/// The ones in the menu on Home, in their order.
pub fn pinned(cx: &mut App) -> Vec<Entry> {
    let pins = pins(&arrangement(cx));
    split(all(cx), &pins).0
}

/// The keys of everything pinned. Some of it may be hidden, or gone by now.
pub fn pins(now: &Arrangement) -> Vec<String> {
    now.pinned().into_iter().map(str::to_owned).collect()
}

/// Parts those that are pinned, in the order of their keys, from the others.
pub fn split(mut all: Vec<Entry>, pins: &[String]) -> (Vec<Entry>, Vec<Entry>) {
    let take = |key: &String| Some(all.remove(all.iter().position(|entry| entry.key == key.as_str())?));
    (pins.iter().filter_map(take).collect(), all)
}

/// Where a page goes.
#[derive(Clone, Copy)]
pub enum To<'a> {
    /// To where another one is in the menu on Home.
    Where(&'a str),
    /// To the end of that menu.
    Home,
    /// Behind "More", with all the others.
    More,
}

/// What is pinned once a page has gone there.
pub fn moved(now: &Arrangement, key: &str, to: To) -> Vec<String> {
    let mut pins = pins(now);
    match to {
        To::Where(there) => put(&mut pins, key, there),
        To::Home => {
            pins.retain(|pin| pin != key);
            pins.push(key.to_owned());
        }
        // It is there already.
        To::More if now.is_hidden(key) => {}
        To::More => pins.retain(|pin| pin != key),
    }
    pins
}

/// What has to change for that. Somebody who puts a page on Home wants to see it there.
pub fn pinning(now: &Arrangement, key: &str, pins: &[String]) -> Arrangement {
    let mut changes = now.pinning(pins);
    if now.is_hidden(key) && *now.pinned() != *pins {
        changes.pages.entry(key.to_owned()).or_default().hidden = Some(false);
    }
    changes
}

/// Puts a page there for whoever is signed in.
pub fn go(key: &str, to: To, cx: &mut App) {
    let now = arrangement(cx).clone();
    arrange(pinning(&now, key, &moved(&now, key, to)), cx);
}

/// Everything between moves up if it came from before, so that it lands where the pointer is either way.
fn put(keys: &mut Vec<String>, key: &str, there: &str) {
    let Some(to) = keys.iter().position(|pinned| pinned == there).filter(|_| key != there) else { return };
    keys.retain(|pinned| pinned != key);
    keys.insert(to.min(keys.len()), key.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn something_goes_where_somebody_drops_it() {
        let put = |key: &str, there: &str| {
            let mut keys: Vec<String> = ["a", "b", "c"].map(str::to_owned).into();
            put(&mut keys, key, there);
            keys.concat()
        };
        assert_eq!(put("a", "c"), "bca");
        assert_eq!(put("c", "a"), "cab");
        assert_eq!(put("new", "b"), "anewbc");
        assert_eq!(put("a", "a"), "abc");
        assert_eq!(put("a", "gone"), "abc");
    }

    #[test]
    fn a_page_goes_where_somebody_drags_it() {
        let put = |now: &str, key: &str, to| {
            let mut now: Arrangement = serde_json::from_str(now).unwrap();
            now.then(pinning(&now, key, &moved(&now, key, to)));
            let pins = now.pinned().into_iter().filter(|key| !now.is_hidden(key));
            pins.map(|key| &key[..2]).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(put("{}", "mail", To::Home), "me ca ph fi po as ma");
        assert_eq!(put("{}", "mail", To::Where("photos")), "me ca ma ph fi po as");
        assert_eq!(put("{}", "messages", To::Where("photos")), "ca ph me fi po as");
        assert_eq!(put("{}", "photos", To::More), "me ca fi po as");
        let hidden = r#"{"pages":{"photos":{"hidden":true}}}"#;
        assert_eq!(put(hidden, "photos", To::More), "me ca fi po as");
        assert_eq!(put(hidden, "photos", To::Where("messages")), "ph me ca fi po as");
    }
}
