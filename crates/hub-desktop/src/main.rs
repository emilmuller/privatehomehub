#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod desk;
mod desktop;
mod drives;
mod home;
mod hub_details;
mod locate;
mod look;
mod pages;
mod remember;
mod search;
mod sections;
mod settings;
mod share;
mod shortcuts;
mod single;
mod starts;
mod tray;
mod welcome;
mod window_menu;

use tracing_subscriber::EnvFilter;

const NAME: &str = "Private Home Hub";

fn main() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,hub_client=info,homehub=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let asked: Vec<String> = std::env::args().skip(1).collect();
    let open = match asked.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--quit", ..] => return single::quit_other(),
        // From the taskbar, where somebody pinned a part of the app.
        [hub_app::OPEN, key, ..] => Some(key),
        _ => None,
    };
    // With the computer, so that files can be opened and reminders come.
    let is_by_itself = asked.first().is_some_and(|asked| asked == starts::BY_ITSELF);
    let Some(only) = single::only(open) else { return };
    let open = open.map(str::to_owned);
    let app = gpui_kit::application().with_assets(hub_ui::Assets);
    // A click on the icon in the Dock.
    app.on_reopen(desk::show_home);
    app.run(move |cx| {
        hub_ui::init(cx);
        hub_app::init(cx);
        hub_elements_ui::draws(hub_calendar_ui::element, cx);
        hub_elements_ui::draws(hub_files_ui::element, cx);
        look::init(cx);
        desk::init(cx);
        commands::init(cx);
        search::init(cx);
        window_menu::init(cx);
        tray::init(cx);
        drives::init(cx);
        only.listen(cx);
        if is_by_itself {
            return;
        }
        cx.activate(true);
        desk::show_home(cx);
        if let Some(key) = open {
            desk::open(key, cx);
        }
    });
}
