//! Every page there is to open, in the order in which they are on the bar at the bottom of Home and in the search.
//!
//! [`all`] lists every feature and every screen that the AI made, from the first day on, the way this home arranged them.
//! Everybody can put them in another order and hide what they don't use. That is a part of how the pages are arranged, so
//! the hub keeps it, and it is the same on all of their computers.

use gpui_kit::{App, SharedString};
use hub_app::{Badges, Create, go_to, go_to_and, hide_page, open_window, own_section};
use hub_client::protocol::customize::Arrangement;
use hub_ui::{Icon, Picked};

use crate::{
    desk,
    pages::CUSTOMIZE,
    sections::{Is, Place, SETTINGS, all_places, creates, thing},
};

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

/// Everything that is not hidden, in its order.
pub fn all(cx: &mut App) -> Vec<Entry> {
    let places = all_places(cx).into_iter().filter(|place| !place.is_hidden);
    places.map(|place| Entry::of(place, cx)).collect()
}

/// The number of the first page for the keyboard. Home comes before it where there is one.
pub fn first_number(cx: &App) -> usize {
    if desk::has_home(cx) { 2 } else { 1 }
}

/// What has to change so that a page goes where another one is. `places` are all pages in their order, with those that
/// are hidden. Everything between the two makes room, so that it lands where the pointer is.
pub fn moved(places: &[Place], key: &str, there: &str) -> Arrangement {
    let mut order: Vec<String> = places.iter().map(|place| place.key.to_string()).collect();
    put(&mut order, key, there);
    Arrangement { order, ..Default::default() }
}

fn put(keys: &mut Vec<String>, key: &str, there: &str) {
    let find = |wanted: &str| keys.iter().position(|other| other == wanted);
    let (Some(from), Some(to)) = (find(key), find(there)) else { return };
    let it = keys.remove(from);
    keys.insert(to, it);
}

/// Something that a click with the right button offers.
pub struct Choice {
    act: Act,
    key: SharedString,
    name: SharedString,
}

#[derive(Clone, Copy)]
enum Act {
    Open,
    Apart,
    Make(&'static str, Create),
    Hide,
    Customize,
}

impl Choice {
    /// Whether it shows a window, and is not done right where it was picked.
    pub fn leads_away(&self) -> bool {
        !matches!(self.act, Act::Hide)
    }

    pub fn take(&self, cx: &mut App) {
        match self.act {
            Act::Open => desk::open(&self.key, cx),
            Act::Apart => open_apart(&self.key, cx),
            Act::Make(section, create) => go_to_and(section, move |window, cx| (create.make)(window, cx), cx),
            Act::Hide => hide_page(self.key.clone(), self.name.clone(), cx),
            Act::Customize => go_to(CUSTOMIZE.id, cx),
        }
    }
}

/// What a click with the right button offers, first in words.
pub fn choices(key: &SharedString, cx: &mut App) -> (Vec<Picked>, Vec<Choice>) {
    let entry = all(cx).into_iter().find(|entry| entry.key == *key);
    let icon = entry.as_ref().map_or(Icon::Window, |entry| entry.icon);
    let mut all = vec![(Picked::from("Open").icon(icon), Act::Open)];
    // One window has all of the settings.
    if entry.as_ref().is_some_and(|entry| entry.is_whole) && key != SETTINGS {
        all.push((Picked::from("Open in new window").icon(Icon::Window), Act::Apart));
    }
    if let Some((section, create)) = entry.as_ref().and_then(|entry| entry.create) {
        all.push((Picked::from(create.name).icon(Icon::Add).divided(), Act::Make(section, create)));
    }
    if key != SETTINGS {
        all.push((Picked::from("Hide").icon(Icon::Named("eye-off")).divided(), Act::Hide));
        all.push((Picked::from("Customize").icon(CUSTOMIZE.icon), Act::Customize));
    }
    let name = entry.map(|entry| entry.name).unwrap_or_default();
    all.into_iter().map(|(words, act)| (words, Choice { act, key: key.clone(), name: name.clone() })).unzip()
}

/// In a window of its own, even if another one shows it already.
pub fn open_apart(key: &str, cx: &mut App) {
    if let Some(thing) = thing(key, cx) {
        open_window(thing, cx);
    }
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
        assert_eq!(put("b", "c"), "acb");
        assert_eq!(put("a", "a"), "abc");
        assert_eq!(put("a", "gone"), "abc");
    }
}
