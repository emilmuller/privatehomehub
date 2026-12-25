//! Everything there is to open, and what of it is pinned to Home.
//!
//! [`all`] lists every feature and every screen that the AI made, from the first day on, the way this home arranged them.
//! [`pinned`] are the ones in the dock, which everybody chooses for themselves. That is a part of how the pages are
//! arranged, so the hub keeps it, and it is the same on all of their computers.

use gpui_kit::{App, SharedString};
use hub_app::{Badges, Create, arrange, arrangement, own_section};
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

/// The ones in the dock, in their order.
pub fn pinned(cx: &mut App) -> Vec<Entry> {
    let mut all = all(cx);
    let take = |key: String| Some(all.swap_remove(all.iter().position(|entry| entry.key == key.as_str())?));
    keys(cx).into_iter().filter_map(take).collect()
}

/// The keys of everything pinned. Some of it may be hidden, or gone by now.
fn keys(cx: &App) -> Vec<String> {
    arrangement(cx).pinned().into_iter().map(str::to_owned).collect()
}

/// Puts something at the end of the dock, or takes it out.
pub fn pin(key: &str, is_pinned: bool, cx: &mut App) {
    let mut keys = keys(cx);
    keys.retain(|pinned| pinned != key);
    if is_pinned {
        keys.push(key.to_owned());
    }
    arrange(arrangement(cx).pinning(&keys), cx);
}

/// Puts something that is already in the dock, or not yet, to where `there` is.
pub fn place(key: &str, there: &str, cx: &mut App) {
    let mut keys = keys(cx);
    put(&mut keys, key, there);
    arrange(arrangement(cx).pinning(&keys), cx);
}

/// Everything between moves up if it came from before, so that it lands where the pointer is either way.
pub fn put(keys: &mut Vec<String>, key: &str, there: &str) {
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
}
