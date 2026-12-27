//! What the pages need to know about a browser, see [`hub_pages_ui::Device`].
//!
//! Home fills the page. Everything else opens in a window above it, like everywhere else on the desktop.

use std::rc::Rc;

use gpui_kit::{AnyWindowHandle, App, Global};
use hub_app::SignedOut;
use hub_pages_ui::{Device, Leaves, look};
use hub_ui::{Icon, Picked};

use crate::inside::{sign_out, start_again};

/// The window that has all the others in it.
#[derive(Clone, Copy)]
pub struct Page(pub AnyWindowHandle);

impl Global for Page {}

pub fn init(cx: &mut App) {
    look::init(cx);
    let device = Device {
        settings: &[],
        without: &[],
        has_home: |_| true,
        open_hub: show_home,
        search: None,
        leaves,
        stand_on_wall: None,
        hub_here: None,
    };
    hub_pages_ui::is_on(device);
    hub_pages_ui::init(cx);
    cx.observe_global::<SignedOut>(|cx| {
        if cx.global::<SignedOut>().0 {
            start_again();
        }
    })
    .detach();
}

/// Puts the windows above Home away. The bar on it brings them back.
fn show_home(cx: &mut App) {
    let Page(page) = *cx.global();
    for window in cx.windows().into_iter().filter(|window| *window != page) {
        _ = window.update(cx, |_, window, _| window.minimize_window());
    }
    _ = page.update(cx, |_, window, _| window.activate_window());
}

/// Nobody else uses this page, and it locks itself by signing out.
fn leaves() -> Leaves {
    Rc::new(|_| vec![(Picked::from("Sign out").icon(Icon::SignOut).divided(), Rc::new(|_, cx| sign_out(cx)))])
}
