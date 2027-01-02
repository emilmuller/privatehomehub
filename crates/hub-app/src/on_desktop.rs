//! What pages can put on the desktop as a widget, or on Home where a computer has that instead. The widgets are in a part of
//! the app that knows all of these pages, and says at the start how that is done.

use gpui_kit::{App, Global};
use hub_ui::on_desktop::has_place;
use uuid::Uuid;

use crate::say_here;

/// Something that has a widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnDesktop {
    Photo,
    Wall,
    /// One that a program brings, see `hub_protocol::screens::Widget`.
    Program {
        screen: Uuid,
        id: String,
    },
    /// What a program without a widget says in a few words.
    Glance(Uuid),
    /// A device of the smart home.
    Device(Uuid),
    /// What electricity costs.
    Electricity,
}

#[derive(Clone, Copy)]
struct Widgets {
    is_there: fn(&OnDesktop, &mut App) -> bool,
    show: fn(&OnDesktop, bool, &mut App),
}

impl Global for Widgets {}

/// Called once, when the app starts. `show` puts a widget there, or takes it away.
pub fn has_widgets(is_there: fn(&OnDesktop, &mut App) -> bool, show: fn(&OnDesktop, bool, &mut App), cx: &mut App) {
    cx.set_global(Widgets { is_there, show });
}

/// What the button says that calls [`show_on_desktop`].
pub fn show_on_desktop_words(cx: &App) -> &'static str {
    if has_place(cx) { "Show on desktop" } else { "Show on Home" }
}

pub fn is_on_desktop(what: &OnDesktop, cx: &mut App) -> bool {
    let widgets = cx.try_global::<Widgets>().copied();
    widgets.is_some_and(|widgets| (widgets.is_there)(what, cx))
}

/// Puts it there, or takes it away. The desktop and Home may be out of sight, so words say that it worked.
pub fn show_on_desktop(what: &OnDesktop, is_shown: bool, cx: &mut App) {
    let Some(widgets) = cx.try_global::<Widgets>().copied() else { return };
    (widgets.show)(what, is_shown, cx);
    let words = match (has_place(cx), is_shown) {
        (true, true) => "Added to the desktop",
        (true, false) => "Removed from the desktop",
        (false, true) => "Added to Home",
        (false, false) => "Removed from Home",
    };
    say_here(words.into(), cx);
}
