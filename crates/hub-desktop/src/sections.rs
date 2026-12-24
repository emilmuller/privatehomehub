//! Everything there is in the app.

use gpui_kit::{App, px, size};
use hub_app::{Go, Reference, Section, Thing};

use crate::{
    pages,
    settings::{self, Settings},
};

/// In the order in which Home lists them. A new feature adds its section here.
pub static SECTIONS: &[Section] = &[
    hub_messages_ui::MESSAGES,
    hub_posts_ui::POSTS,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_mail_ui::MAIL,
    hub_day_ui::DAY,
    hub_messages_ui::MAP,
    hub_weather_ui::WEATHER,
    hub_house_ui::HOUSE,
    hub_papers_ui::PAPERWORK,
    hub_wiki_ui::WIKI,
    hub_files_ui::PHOTOS,
    hub_files_ui::FILES,
    hub_chat_ui::WORKSHOP,
    hub_homes_ui::OTHER_HOMES,
    pages::PEOPLE,
    // In the window with the settings.
    pages::YOUR_HOME,
    pages::DEVICES,
    pages::FILES_HERE,
    hub_import_ui::BRING,
    pages::NOTIFICATIONS,
    hub_chat_ui::MIND,
    hub_chat_ui::MODELS,
    hub_chat_ui::SEARCH,
    hub_house_ui::PLUGINS,
    hub_apps_ui::CONNECTED_APPS,
    hub_files_ui::BACKUPS,
    pages::RESTORE_POINTS,
    pages::UPDATES,
];

/// The key of the settings. Which one is open stands behind a colon.
pub const SETTINGS: &str = "settings";

/// The sections that have windows of their own, for whoever is signed in.
pub fn places(cx: &App) -> Vec<&'static Section> {
    let has_windows =
        |section: &&Section| !section.setting && !section.unlisted && section.within.is_none() && section.is_for_me(cx);
    SECTIONS.iter().filter(has_windows).collect()
}

pub fn section(id: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|section| section.id == id)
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

/// How to open something that the hub keeps, if one of the sections can.
pub fn way(thing: &Reference, cx: &App) -> Option<Go> {
    SECTIONS.iter().filter(|section| section.is_for_me(cx)).find_map(|section| (section.opens?)(thing, cx))
}

pub fn settings(section: Option<&'static Section>) -> Thing {
    let key = section.map_or_else(|| SETTINGS.into(), |section| format!("{SETTINGS}:{}", section.id));
    let mut thing = Thing::new(key, "Settings", hub_ui::Icon::Settings, (980., 700.), move |window, cx| {
        hub_app::keep_in(window, cx, |window, cx| Settings::new(section, window, cx))
    });
    thing.least = size(px(700.), px(480.));
    thing.rail(settings::LIST).whole()
}
