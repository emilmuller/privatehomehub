//! All the windows together: Home, where everybody starts, where a click leads, and what happens to everything when
//! somebody leaves.

use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Global, Task, WeakEntity, Window, px, size};
use hub_app::{
    APP_ID, Account, Destination, Goal, Section, SignedOut, Things, close_own_windows, keep_in, reopen_windows, show,
    show_and, show_window, shown_in, usual_place,
};
use hub_screens_ui::Screens;
use hub_ui::close_dialogs;

use crate::{
    NAME,
    desktop::Desktop,
    remember, sections,
    sections::{SECTIONS, section, thing},
    settings::Settings,
    welcome::Arrival,
};

/// The name of the window with Home, under which its place is remembered.
pub const HOME: &str = "home";

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Home, if it is open.
#[derive(Default)]
struct Desk {
    home: Option<(AnyWindowHandle, WeakEntity<Desktop>)>,
    is_opening: bool,
    /// What to open as soon as somebody is in.
    wanted: Option<String>,
}

impl Global for Desk {}

pub fn init(cx: &mut App) {
    cx.set_global(Desk::default());
    cx.set_global(Things(sections::thing));
    cx.observe_global::<Destination>(|cx| {
        // Taking it is a change too, which leads here once more.
        if cx.global::<Destination>().0.is_none() {
            return;
        }
        if let Some((goal, then)) = cx.global_mut::<Destination>().0.take() {
            go(goal, then, cx);
        }
    })
    .detach();
    cx.observe_global::<SignedOut>(|cx| {
        if cx.global::<SignedOut>().0 {
            cx.global_mut::<SignedOut>().0 = false;
            if Account::is_in(cx) {
                let ready = remember::lock(&Account::session(cx), cx);
                leave(Arrival::SignedOut(Some("You were signed out on this device.".into())), ready, cx);
            }
        }
    })
    .detach();
    cx.on_window_closed(|cx, window| {
        let desk = cx.global_mut::<Desk>();
        if desk.home.as_ref().is_some_and(|(home, _)| home.window_id() == window) {
            desk.home = None;
        }
    })
    .detach();
}

/// Brings Home to the front, or opens it. Until somebody is in, it is the door.
pub fn show_home(cx: &mut App) {
    let desk = cx.global_mut::<Desk>();
    if let Some((window, _)) = &desk.home {
        let window = *window;
        return show_window(window, cx);
    }
    if std::mem::replace(&mut desk.is_opening, true) {
        return;
    }
    let bounds = usual_place(HOME, size(px(1100.), px(780.)), cx);
    let options = hub_ui::app_window_options(NAME.into(), APP_ID, bounds, size(px(340.), px(460.)));
    let opening = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Desktop::new(window, cx)));
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            cx.global_mut::<Desk>().is_opening = false;
            match opened {
                Ok((window, desktop)) => {
                    cx.global_mut::<Desk>().home = Some((window, desktop.downgrade()));
                    show_window(window, cx);
                }
                Err(error) => tracing::error!(%error, "the window could not be opened"),
            }
        });
    })
    .detach();
}

/// Opens the thing with this key, now or as soon as somebody is in.
pub fn open(key: String, cx: &mut App) {
    if !Account::is_in(cx) {
        cx.global_mut::<Desk>().wanted = Some(key);
        show_home(cx);
    } else if let Some(section) = section(&key).filter(|section| section.within.is_some()) {
        go(Goal::Section(section.id), None, cx);
    } else if let Some(thing) = thing(&key, cx) {
        show(thing, cx);
    } else {
        show_home(cx);
    }
}

/// Leads to something in the window that has it, or in a new one.
fn go(goal: Goal, then: Option<Then>, cx: &mut App) {
    if !Account::is_in(cx) {
        return;
    }
    let thing = match goal {
        Goal::Section(id) => match section(id) {
            Some(section) if section.setting => return open_settings(Some(section), cx),
            Some(part) if let Some(within) = part.within => {
                let Some(whole) = section(within.section) else { return };
                let enter: Then = Box::new(move |window, cx| {
                    (within.enter)(window, cx);
                    if let Some(then) = then {
                        then(window, cx);
                    }
                });
                return show_and(whole.thing(), Some(enter), cx);
            }
            Some(section) => Some(section.thing()),
            None => None,
        },
        Goal::Screen(id) => Some(hub_screens_ui::thing(id, cx)),
        Goal::ScreenCalled(name) => {
            let known = Screens::all(cx).read(cx).called(&name).map(|screen| screen.id);
            known.map(|id| hub_screens_ui::thing(id, cx))
        }
    };
    if let Some(thing) = thing {
        show_and(thing, then, cx);
    }
}

/// Opens the settings at one of them.
pub fn open_settings(section: Option<&'static Section>, cx: &mut App) {
    let turn = section.map(|section| -> Then {
        Box::new(move |window, cx| {
            keep_in(window, cx, |window, cx| Settings::new(Some(section), window, cx))
                .update(cx, |settings, cx| settings.open(section, window, cx));
        })
    });
    match turn {
        Some(turn) => show_and(sections::settings(section), Some(turn), cx),
        None => show(sections::settings(None), cx),
    }
}

/// Which section a window shows, for what depends on where somebody is.
pub fn section_in(window: &Window, cx: &App) -> Option<&'static Section> {
    let key = shown_in(window.window_handle().window_id(), cx)?;
    section(key.split(':').next().unwrap_or_default())
}

/// Somebody came in: starts what every section does in the background, and puts their windows back.
pub fn come_in(cx: &mut App) {
    for section in SECTIONS {
        if let Some(start) = section.start.filter(|_| section.is_for_me(cx)) {
            start(cx);
        }
    }
    Screens::all(cx);
    reopen_windows(cx);
    if let Some(key) = cx.global_mut::<Desk>().wanted.take() {
        open(key, cx);
    }
}

/// Somebody leaves. Nothing of theirs stays on the screen, in any window, and Home goes back to being the door. `ready`
/// is done when they have put their things away.
pub fn leave(arrival: Arrival, ready: Task<()>, cx: &mut App) {
    close_own_windows(cx);
    close_dialogs(cx);
    Account::leave(cx);
    let home = cx.global::<Desk>().home.clone();
    let Some((window, desktop)) = home else {
        // Whoever comes next finds the door.
        ready.detach();
        return show_home(cx);
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            desktop.update(cx, |desktop, cx| desktop.to_the_door(arrival, ready, window, cx))
        });
    });
}
