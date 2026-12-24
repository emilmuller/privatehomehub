#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod code;
mod commands;
mod desk;
mod desktop;
mod drives;
mod home;
mod hub_details;
mod locate;
mod lock;
mod look;
mod menus;
mod pages;
mod remember;
mod search;
mod sections;
mod settings;
mod share;
mod shortcuts;
mod single;
mod start_by_itself;
mod tray;
mod welcome;
mod window_menu;

use tracing_subscriber::EnvFilter;

use crate::single::Ask;

const NAME: &str = "Private Home Hub";

fn main() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,hub_client=info,homehub=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let asked: Vec<String> = std::env::args().skip(1).collect();
    let ask = match asked.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--quit", ..] => return single::quit_other(),
        // From the taskbar, where somebody pinned a part of the app, or picked something from its menu.
        [hub_app::OPEN, key, ..] => Some(Ask::Thing(key.into())),
        [menus::NEW, section, ..] => Some(Ask::New(section.into())),
        [menus::SEARCH, ..] => Some(Ask::Search),
        // Only to be there, without a window.
        [start_by_itself::QUIET, ..] => None,
        _ => Some(Ask::Home),
    };
    let Some(only) = single::only(ask.as_ref()) else { return };
    // Whoever has to say first who they are sees the earth meanwhile.
    if ask.is_some() && !matches!(&remember::people()[..], [person] if person.way_in == remember::WayIn::Open) {
        hub_ui::expect_earth();
    }
    let app = gpui_kit::application().with_assets(hub_ui::Assets);
    // A click on the icon in the Dock.
    app.on_reopen(desk::show_home);
    app.run(move |cx| {
        hub_ui::init(cx);
        hub_app::init(cx);
        hub_elements_ui::draws(hub_calendar_ui::element, cx);
        hub_elements_ui::draws(hub_files_ui::element, cx);
        hub_elements_ui::draws(hub_house_ui::element, cx);
        look::init(cx);
        desk::init(cx);
        commands::init(cx);
        menus::init(cx);
        search::init(cx);
        window_menu::init(cx);
        tray::init(cx);
        drives::init(cx);
        lock::init(cx);
        only.listen(cx);
        let Some(ask) = ask else { return desk::wait_quietly(cx) };
        cx.activate(true);
        desk::show_home(cx);
        desk::does(ask, cx);
    });
}
