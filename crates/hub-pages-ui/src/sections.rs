//! Everything there is in the app.

use std::{rc::Rc, sync::LazyLock};

use gpui_kit::{App, Context, SharedString, px, size};
use hub_app::{Create, Go, Hit, Reference, Section, Thing, arrangement, go_to_screen, on_arrangement};
use hub_client::protocol::{
    changes::has_entry,
    customize::{self, Arrangement, BuiltIn},
};
use hub_screens_ui::Screens;
use hub_ui::Icon;
use hub_views::pages::{self, Page};
use uuid::Uuid;

use crate::{
    device::device,
    leads::open_settings,
    pages as ours,
    settings::{self, Settings},
};

/// A new feature adds its section here.
static PLACES: &[Section] = &[
    hub_messages_ui::MESSAGES,
    hub_posts_ui::POSTS,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_mail_ui::MAIL,
    hub_atlas_ui::MAP,
    hub_weather_ui::WEATHER,
    hub_house_ui::HOUSE,
    hub_wiki_ui::INSTRUCTIONS,
    hub_wiki_ui::SKILLS,
    hub_wiki_ui::WIKI,
    hub_files_ui::PHOTOS,
    hub_files_ui::FILES,
    hub_homes_ui::OTHER_HOMES,
    ours::PEOPLE,
    hub_day_ui::ATTENTION,
    hub_widgets_ui::WIDGETS,
];

/// Those in the window with the settings, by whom they are for. Somebody who looks for something reads a few headings
/// first, and not a dozen names. What only one kind of device has is not among them, see [`settings_for`].
static SETTINGS_FOR: &[(&str, &[Section])] = &[
    (
        "You",
        &[
            ours::APPEARANCE,
            ours::BACKGROUND,
            ours::HOME_SCREEN,
            ours::CUSTOMIZE,
            ours::SECURITY,
            ours::PRIVACY,
            hub_connections_ui::CONNECTIONS,
        ],
    ),
    ("Apps", &[hub_mail_ui::MAIL_SETTINGS, hub_calendar_ui::CALENDAR_SETTINGS, hub_atlas_ui::MAP_SETTINGS]),
    ("This computer", &[]),
    ("AI", &[hub_chat_ui::MIND, hub_chat_ui::MODELS, hub_chat_ui::COMPUTERS]),
    ("Your hub", &[ours::YOUR_HOME, hub_activity_ui::ACTIVITY, hub_files_ui::BACKUPS, ours::HUB_COMPUTER]),
];

/// The settings of this device below their headings: those that every device has, and its own after them. One of its own
/// with the same id stands in for another.
pub fn settings_for() -> &'static [(&'static str, Vec<&'static Section>)] {
    static ALL: LazyLock<Vec<(&str, Vec<&Section>)>> = LazyLock::new(|| {
        let mut all: Vec<(&str, Vec<&Section>)> =
            SETTINGS_FOR.iter().map(|(name, settings)| (*name, settings.iter().collect())).collect();
        for (name, own) in device().settings {
            for section in *own {
                let settings = &mut all.iter_mut().find(|(heading, _)| heading == name).expect("a known heading").1;
                match settings.iter_mut().find(|shared| shared.id == section.id) {
                    Some(shared) => *shared = section,
                    None => settings.push(section),
                }
            }
        }
        for (_, settings) in &mut all {
            settings.retain(|section| works(section));
        }
        all
    });
    &ALL
}

fn works(section: &Section) -> bool {
    !device().without.contains(&section.id)
}

/// All of them, the settings last.
pub fn sections() -> impl Iterator<Item = &'static Section> {
    let settings = settings_for().iter().flat_map(|(_, settings)| settings.iter().copied());
    PLACES.iter().filter(|section| works(section)).chain(settings)
}

/// The key of the settings. Which one is open stands behind a colon.
pub const SETTINGS: &str = customize::SETTINGS;

/// A page that people can open: one of ours, one that a program makes, or the settings.
#[derive(Clone)]
pub struct Place {
    /// What it is called in an [`Arrangement`], and what [`leads::open`](crate::leads::open) takes.
    pub key: SharedString,
    pub name: SharedString,
    /// The name it has where nobody changed it.
    pub usual_name: SharedString,
    /// What it is for, in a few words.
    pub about: SharedString,
    pub icon: Icon,
    /// Whether only this person has it.
    pub is_private: bool,
    pub is_hidden: bool,
    pub is: Is,
}

#[derive(Clone, Copy)]
pub enum Is {
    Ours(&'static Section),
    Screen(Uuid),
    Settings,
}

impl Place {
    pub fn section(&self) -> Option<&'static Section> {
        match self.is {
            Is::Ours(section) => Some(section),
            Is::Screen(_) | Is::Settings => None,
        }
    }
}

/// Every page there is for whoever is signed in, in the order and with the names that they or their home gave them. Those
/// that are hidden are among them.
pub fn all_places(cx: &mut App) -> Vec<Place> {
    let arrangement = arrangement(cx).clone();
    arranged_places(&arrangement, cx)
}

/// The same for any arrangement, such as that of everyone.
pub fn arranged_places(arrangement: &Arrangement, cx: &mut App) -> Vec<Place> {
    let screens = Screens::all(cx).read(cx).list();
    let ours = listed(cx).map(|section| BuiltIn { id: section.id, name: section.name, about: section.about });
    let place = |page: Page| {
        let (is, icon) = match page.is {
            pages::Is::BuiltIn => {
                let section = section(&page.key)?;
                (Is::Ours(section), page.icon.as_deref().and_then(Icon::named).unwrap_or(section.icon))
            }
            pages::Is::Screen(id) => (Is::Screen(id), hub_screens_ui::icon(page.icon.as_deref().unwrap_or_default())),
            pages::Is::Settings => (Is::Settings, Icon::Settings),
        };
        Some(Place {
            key: page.key.into(),
            name: page.name.into(),
            usual_name: page.usual_name.into(),
            about: page.about.into(),
            icon,
            is_private: page.is_private,
            is_hidden: page.is_hidden,
            is,
        })
    };
    pages::pages(ours, screens, arrangement).into_iter().filter_map(place).collect()
}

/// Calls `then` when there is another page or one is gone, and when somebody arranged them in another way.
pub fn on_places<V: 'static>(cx: &mut Context<V>, then: fn(&mut V, &mut Context<V>)) {
    on_arrangement(cx, then);
    let screens = Screens::all(cx);
    cx.observe(&screens, move |this, _, cx| then(this, cx)).detach();
}

/// Every feature that somebody can open, also what is a part of something else, for whoever is signed in.
pub fn listed(cx: &App) -> impl Iterator<Item = &'static Section> {
    PLACES.iter().filter(|section| works(section) && !section.unlisted && section.is_for_me(cx))
}

/// What somebody can make in a section. That is nothing of ours if another page stands in for it.
pub fn creates(section: &Section, cx: &mut App) -> Option<Create> {
    section.create.filter(|_| Screens::all(cx).read(cx).instead_of(section.id).is_none())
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
    if id == hub_files_ui::TEXT {
        return Some(hub_files_ui::text(rest.parse().ok()?));
    }
    if id == hub_files_ui::DOCUMENT {
        return Some(hub_files_ui::document(rest.parse().ok()?));
    }
    let section = section(id).filter(|section| !section.setting && section.is_for_me(cx))?;
    if !rest.is_empty() {
        return (section.things?)(rest, cx);
    }
    let whole = section.within.map_or(Some(section), |within| self::section(within.section))?;
    Some(hub_screens_ui::section_thing(whole, cx))
}

/// How to open something that the hub keeps, if one of the sections can. A letter can be in several of them.
pub fn way(thing: &Reference, cx: &App) -> Option<Go> {
    if let Some(paper) = thing.is("home", "paper") {
        return Some(Rc::new(move |_, cx| hub_day_ui::open_paper(paper, cx)));
    }
    // What the assistant built: a page, or what it did with the app itself.
    if let Some(page) = thing.is("home", "page") {
        return Some(Rc::new(move |_, cx| go_to_screen(page, cx)));
    }
    if thing.is("home", "app menu").is_some() {
        return Some(Rc::new(|_, cx| open_settings(Some(&ours::CUSTOMIZE), cx)));
    }
    let way = sections().filter(|section| section.is_for_me(cx)).find_map(|section| (section.opens?)(thing, cx));
    // What the assistant made a table for may have no page at all, and people can still see what there is. The pages for
    // talks know all that this person can read, so there is nothing to see of any other.
    let is_talk = matches!(thing.source.as_str(), "messages" | "conversations");
    let has_entry = !is_talk && has_entry(&thing.source, &thing.kind);
    way.or_else(|| Some(shown(thing, cx)?.open))
        .or_else(|| hub_find_ui::show_on_page(thing))
        .or_else(|| has_entry.then(|| hub_find_ui::show_entry(thing.clone())))
}

/// What a section knows about it that the search of the hub does not.
pub fn shown(thing: &Reference, cx: &App) -> Option<Hit> {
    sections().filter(|section| section.is_for_me(cx)).find_map(|section| (section.shown?)(thing, cx))
}

pub fn settings(section: Option<&'static Section>) -> Thing {
    let key = section.map_or_else(|| SETTINGS.into(), |section| format!("{SETTINGS}:{}", section.id));
    let mut thing = Thing::new(key, "Settings", Icon::Settings, (980., 700.), move |window, cx| {
        hub_app::keep_in(window, cx, |window, cx| Settings::new(section, window, cx))
    });
    thing.least = size(px(700.), px(480.));
    thing.rail(settings::LIST).whole()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_says_who_can_see_what_is_on_it() {
        let silent: Vec<_> = sections().filter(|section| section.seen.is_none()).map(|section| section.name).collect();
        assert!(silent.is_empty(), "Say who can see what is on these pages with `Section::seen`: {silent:?}");
    }
}
