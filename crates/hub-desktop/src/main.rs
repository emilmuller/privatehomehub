#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod desk;
mod desktop;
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
mod tray;
mod welcome;
mod window_menu;

use tracing_subscriber::EnvFilter;

const NAME: &str = "Private Home Hub";

fn main() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,hub_client=info,homehub=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    if std::env::args().nth(1).is_some_and(|asked| asked == "--quit") {
        return single::quit_other();
    }
    let Some(only) = single::only() else { return };
    let app = gpui_kit::application().with_assets(hub_ui::Assets);
    // A click on the icon in the Dock.
    app.on_reopen(desk::show_home);
    app.run(|cx| {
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
        only.listen(cx);
        cx.activate(true);
        desk::show_home(cx);
    });
}
