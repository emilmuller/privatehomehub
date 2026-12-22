#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop;
mod hub_details;
mod locate;
mod look;
mod pages;
mod remember;
mod share;
mod shell;
mod welcome;

use gpui_kit::prelude::*;
use gpui_kit::{px, size};
use tracing_subscriber::EnvFilter;

const NAME: &str = "Private Home Hub";
const APP_ID: &str = "PrivateHomeHub";

fn main() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,hub_client=info,homehub=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    gpui_kit::application().with_assets(hub_ui::Assets).run(|cx| {
        hub_ui::init(cx);
        hub_app::init(cx);
        look::init(cx);
        cx.activate(true);
        let options = hub_ui::app_window_options(NAME, APP_ID, size(px(1240.), px(800.)), cx);
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| desktop::Desktop::new(window, cx)))
            .detach_and_log_err(cx);
    });
}
