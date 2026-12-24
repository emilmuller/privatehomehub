//! What can be done from outside of the app: the menus of our icons on the taskbar of Windows, and of the one in the Dock
//! of a Mac.

use gpui_kit::{Action, App, MenuItem};
use hub_app::{Quick, fill_taskbar_menus};
use hub_ui::Icon;
use serde::Deserialize;

use crate::{
    commands, desk,
    sections::{SETTINGS, places},
};

/// What the program takes to make something new, before the id of the section.
pub const NEW: &str = "--new";
/// What it takes to search everything.
pub const SEARCH: &str = "--search";

/// Makes something new in the section with this id.
#[derive(Clone, PartialEq, Deserialize, Action)]
#[action(namespace = app, no_json)]
struct MakeNew(&'static str);

pub fn init(cx: &mut App) {
    cx.on_action(|MakeNew(section): &MakeNew, cx| desk::make_new(section, cx));
}

/// Offers what whoever is signed in can do.
pub fn fill(cx: &App) {
    let new: Vec<_> = places(cx).into_iter().filter_map(|section| Some((section, section.create?.name))).collect();
    if cfg!(target_os = "macos") {
        let mut menu: Vec<_> = new.iter().map(|(section, name)| MenuItem::action(*name, MakeNew(section.id))).collect();
        menu.push(MenuItem::separator());
        menu.push(MenuItem::action("Search everything", commands::Search));
        return cx.set_dock_menu(menu);
    }
    let make = |(section, name): &(&hub_app::Section, &str)| Quick {
        name: (*name).into(),
        icon: section.icon,
        ask: format!("{NEW} {}", section.id),
    };
    let mut all: Vec<Quick> = new.iter().map(make).collect();
    all.push(Quick { name: "Search everything".into(), icon: Icon::Named("search-place"), ask: SEARCH.into() });
    all.push(Quick { name: "Settings".into(), icon: Icon::Settings, ask: format!("{} {SETTINGS}", hub_app::OPEN) });
    let mut menus = vec![(None, all)];
    menus.extend(new.iter().map(|new| (Some(new.0.id), vec![make(new)])));
    fill_taskbar_menus(menus, cx);
}
