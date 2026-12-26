#![windows_subsystem = "windows"]

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod anywhere;
mod as_apps;
mod assistant_panel;
mod at_taskbar;
mod code;
mod commands;
mod desk;
mod desktop;
mod dock;
mod drives;
mod floating;
mod handing;
mod home;
mod hub_details;
mod installing;
mod locate;
mod lock;
mod look;
mod menus;
mod pages;
mod passkeys;
mod pill;
mod quick_add;
mod remember;
mod screenshots;
mod search;
mod sections;
mod send_to;
mod settings;
mod share;
mod shortcuts;
mod sign_in_photo;
mod single;
mod start_by_itself;
mod tray;
mod updates;
mod wallpaper;
mod welcome;
mod window_menu;

use tracing_subscriber::EnvFilter;

use crate::single::Ask;

const NAME: &str = "Private Home Hub";

/// Where the app keeps what it downloads when somebody needs it. It goes with the programs when they are uninstalled.
fn extras() -> std::path::PathBuf {
    let programs = hub_setup::is_installed().then(|| hub_setup::programs_folder().ok()).flatten();
    programs.or_else(hub_app::folder).unwrap_or_default().join("extras")
}

fn main() {
    // The reader of web pages warns of every text that is misplaced in a table, which is in most emails.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("warn,html5ever=error,hub_client=info,homehub=info"));
    // A thread of its own writes it, because the one that says something is mostly the one that draws the windows.
    let (log, _writes_the_rest_at_the_end) = tracing_appender::non_blocking(std::io::stdout());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(log).init();

    let mut asked: Vec<String> = std::env::args().skip(1).collect();
    if installing::does(&mut asked) {
        return;
    }
    let mut is = |what: &str| {
        let is = asked.first().is_some_and(|first| first == what);
        if is {
            asked.remove(0);
        }
        is
    };
    let is_again = is(updates::AGAIN);
    if is_again {
        single::quit_other();
    }
    let on_trial = is(updates::ON_TRIAL);
    let ask = match asked.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--quit", ..] => return single::quit_other(),
        // From the taskbar, where somebody pinned a part of the app, or picked something from its menu.
        [hub_app::OPEN, key, ..] => Some(Ask::Thing(key.into())),
        [menus::NEW, section, ..] => Some(Ask::New(section.into())),
        [menus::SEARCH, ..] => Some(Ask::Search),
        [menus::QUICK_ADD, ..] => Some(Ask::QuickAdd),
        [menus::ASSISTANT, ..] => Some(Ask::Assistant),
        [hub_setup::SEND_TO, ref files @ ..] => Some(Ask::SendTo(files.iter().map(Into::into).collect())),
        [hub_setup::HANDLE, handed, ..] => Some(hub_app::Handed::from_words(handed).map_or(Ask::Hub, Ask::Open)),
        [menus::WALL, ..] => Some(Ask::Wall),
        // Only to be there, without a window.
        [hub_app::QUIET, ..] => None,
        _ => Some(Ask::Hub),
    };
    let Some(mut only) = single::only(ask.as_ref()) else { return };
    if !on_trial && updates::is_waiting() {
        // The new one wants to be the only one.
        drop(only);
        if updates::take_over(&asked) {
            return;
        }
        let Some(again) = single::only(ask.as_ref()) else { return };
        only = again;
    }
    hub_extras::keep_in(extras());
    // Whoever has to say first who they are sees it meanwhile.
    if ask.is_some() && !remember::comes_in_quietly() {
        look::first_scene().into_iter().for_each(hub_ui::expect_scene);
    }
    let app = gpui_kit::application().with_assets(hub_ui::Assets);
    // A click on the icon in the Dock.
    app.on_reopen(desk::open_hub);
    app.run(move |cx| {
        hub_ui::init(cx);
        hub_app::init(cx);
        hub_find_ui::init(cx);
        hub_elements_ui::asks(hub_chat_ui::ask, hub_chat_ui::press, cx);
        hub_elements_ui::draws(hub_calendar_ui::element, cx);
        hub_elements_ui::draws(hub_files_ui::element, cx);
        hub_elements_ui::draws(hub_house_ui::element, cx);
        hub_elements_ui::shows_photos(hub_files_ui::designed_photo, cx);
        look::init(cx);
        sign_in_photo::init(cx);
        desk::init(cx);
        commands::init(cx);
        menus::init(cx);
        as_apps::init(cx);
        search::init(cx);
        quick_add::init(cx);
        pill::init(cx);
        send_to::init(cx);
        anywhere::init(cx);
        window_menu::init(cx);
        tray::init(cx);
        at_taskbar::init(cx);
        drives::init(cx);
        lock::init(cx);
        updates::init(on_trial, cx);
        cx.background_executor()
            .spawn(async { hub_setup::keep_entry(hub_app::app_id(), &handing::all_opens()) })
            .detach();
        only.listen(cx);
        // What hangs on the wall shows Home right after the computer has started.
        let ask = ask.or_else(|| look::is_on_wall(cx).then_some(Ask::Hub));
        let Some(ask) = ask else { return desk::wait_quietly(cx) };
        cx.activate(true);
        if is_again && matches!(ask, Ask::Hub) {
            return desk::go_on(cx);
        }
        desk::does(ask, cx);
    });
}
