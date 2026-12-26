//! What can be done from outside of the app: the menus of our icons on the taskbar of Windows, and of the one in the Dock
//! of a Mac.

use gpui_kit::{Action, App, MenuItem};
use hub_app::{Account, Quick, arrangement, fill_taskbar_menus, when_arranged};
use hub_ui::Icon;
use serde::Deserialize;

use crate::{
    commands, desk,
    sections::{SETTINGS, creates, listed},
};

/// What the program takes to make something new, before the id of the section.
pub const NEW: &str = "--new";
/// What it takes to search everything.
pub const SEARCH: &str = "--search";
/// What it takes to open quick add, for a shortcut in the settings of a desktop that has no other way.
pub const QUICK_ADD: &str = "--quick-add";
/// The same for the small window of the assistant.
pub const ASSISTANT: &str = "--ask";

/// What it takes to show Home in full screen, for a tablet on the wall.
pub const WALL: &str = "--home";

/// Makes something new in the section with this id.
#[derive(Clone, PartialEq, Deserialize, Action)]
#[action(namespace = app, no_json)]
struct MakeNew(&'static str);

pub fn init(cx: &mut App) {
    cx.on_action(|MakeNew(section): &MakeNew, cx| desk::make_new(section, cx));
    when_arranged(
        |cx| {
            if Account::is_in(cx) {
                fill(cx);
            }
        },
        cx,
    );
}

/// Offers what whoever is signed in can do.
pub fn fill(cx: &mut App) {
    let sections = listed(cx).filter(|section| section.within.is_none() && !arrangement(cx).is_hidden(section.id));
    let sections: Vec<_> = sections.collect();
    let new = sections.into_iter().filter_map(|section| Some((section, creates(section, cx)?.name)));
    let new: Vec<_> = new.collect();
    if cfg!(target_os = "macos") {
        let mut menu: Vec<_> = new.iter().map(|(section, name)| MenuItem::action(*name, MakeNew(section.id))).collect();
        menu.push(MenuItem::separator());
        menu.push(MenuItem::action("Search", commands::Search));
        return cx.set_dock_menu(menu);
    }
    let make = |(section, name): &(&hub_app::Section, &str)| Quick {
        name: (*name).into(),
        icon: section.icon,
        ask: format!("{NEW} {}", section.id),
    };
    let mut all: Vec<Quick> = new.iter().map(make).collect();
    all.push(Quick { name: "Search".into(), icon: Icon::Named("search-place"), ask: SEARCH.into() });
    all.push(Quick { name: "Settings".into(), icon: Icon::Settings, ask: format!("{} {SETTINGS}", hub_app::OPEN) });
    let mut menus = vec![(None, all)];
    menus.extend(new.iter().map(|new| (Some(new.0.id), vec![make(new)])));
    fill_taskbar_menus(menus, cx);
}
