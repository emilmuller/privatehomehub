//! Everything there is in the app.

use std::rc::Rc;

use gpui_kit::{App, px, size};
use hub_app::{Go, Reference, Section, Thing};

use crate::{
    pages,
    settings::{self, Settings},
};

/// A new feature adds its section here.
static PLACES: &[Section] = &[
    hub_messages_ui::MESSAGES,
    hub_posts_ui::POSTS,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_mail_ui::MAIL,
    hub_messages_ui::MAP,
    hub_weather_ui::WEATHER,
    hub_house_ui::HOUSE,
    hub_wiki_ui::WIKI,
    hub_files_ui::PHOTOS,
    hub_files_ui::FILES,
    hub_homes_ui::OTHER_HOMES,
    pages::PEOPLE,
];

/// Those in the window with the settings, by whom they are for. Somebody who looks for something reads a few headings
/// first, and not a dozen names.
pub static SETTINGS_FOR: &[(&str, &[Section])] = &[
    ("You", &[pages::APPEARANCE, pages::DEVICES, pages::PASSKEYS, hub_apps_ui::CONNECTED_APPS, hub_import_ui::BRING]),
    ("This computer", &[pages::NOTIFICATIONS, hub_calls_ui::CALL_SETTINGS, pages::START_AND_LOCK, pages::FILES_HERE]),
    ("AI", &[hub_chat_ui::MIND, hub_chat_ui::MODELS, hub_chat_ui::SEARCH]),
    ("Your hub", &[pages::YOUR_HOME, hub_house_ui::PLUGINS, hub_files_ui::BACKUPS, pages::UPDATES]),
];

/// All of them, the settings last.
pub fn sections() -> impl Iterator<Item = &'static Section> {
    PLACES.iter().chain(SETTINGS_FOR.iter().flat_map(|(_, settings)| *settings))
}

/// The key of the settings. Which one is open stands behind a colon.
pub const SETTINGS: &str = "settings";

/// The sections that have windows of their own, for whoever is signed in.
pub fn places(cx: &App) -> Vec<&'static Section> {
    let has_window = |section: &&Section| !section.unlisted && section.within.is_none() && section.is_for_me(cx);
    PLACES.iter().filter(has_window).collect()
}

/// Everything that somebody can open, also what is a part of something else, for whoever is signed in.
pub fn listed(cx: &App) -> impl Iterator<Item = &'static Section> {
    PLACES.iter().filter(|section| !section.unlisted && section.is_for_me(cx))
}

pub fn section(id: &str) -> Option<&'static Section> {
    sections().find(|section| section.id == id)
}

/// Whatever has this key, to show it in a window or a tab.
pub fn thing(key: &str, cx: &mut App) -> Option<Thing> {
    let (id, rest) = key.split_once(':').unwrap_or((key, ""));
    if id == SETTINGS {
        return Some(settings(section(rest).filter(|section| section.setting && section.is_for_me(cx))));
    }
    if id == hub_screens_ui::SCREEN {
        return Some(hub_screens_ui::thing(rest.parse().ok()?, cx));
    }
    let section = section(id).filter(|section| !section.setting && section.is_for_me(cx))?;
    if !rest.is_empty() {
        return (section.things?)(rest, cx);
    }
    Some(match section.within {
        Some(within) => self::section(within.section)?.thing(),
        None => section.thing(),
    })
}

/// How to open something that the hub keeps, if one of the sections can. A letter can be in several of them.
pub fn way(thing: &Reference, cx: &App) -> Option<Go> {
    if let Some(paper) = thing.is("home", "paper") {
        return Some(Rc::new(move |window, cx| hub_day_ui::open_paper(paper, window, cx)));
    }
    sections().filter(|section| section.is_for_me(cx)).find_map(|section| (section.opens?)(thing, cx))
}

pub fn settings(section: Option<&'static Section>) -> Thing {
    let key = section.map_or_else(|| SETTINGS.into(), |section| format!("{SETTINGS}:{}", section.id));
    let mut thing = Thing::new(key, "Settings", hub_ui::Icon::Settings, (980., 700.), move |window, cx| {
        hub_app::keep_in(window, cx, |window, cx| Settings::new(section, window, cx))
    });
    thing.least = size(px(700.), px(480.));
    thing.rail(settings::LIST).whole()
}
