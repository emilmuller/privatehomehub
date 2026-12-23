//! All the windows together: which main windows there are, where a click leads, and what happens to everything when
//! somebody leaves.

use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Entity, Global, Task, WeakEntity, Window, WindowId, px, size};
use hub_app::{
    APP_ID, Account, Destination, Goal, OwnWindow, Section, SignedOut, close_own_windows, open_window, own_window,
    show_window, shown_in, tear_off, usual_place, windows_to_reopen,
};
use hub_screens_ui::Screens;
use hub_ui::close_dialogs;
use uuid::Uuid;

use crate::{
    NAME,
    desktop::Desktop,
    remember,
    settings::Settings,
    shell::{Place, SECTIONS},
    welcome::Arrival,
};

/// The key of the window with the settings.
pub const SETTINGS: &str = "settings";
const MAIN: &str = "main";

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

/// The main windows, the one that was used last at the end.
#[derive(Default)]
struct Desk {
    mains: Vec<(AnyWindowHandle, WeakEntity<Desktop>)>,
    /// Whether the windows of the person who is signed in were opened again.
    is_set: bool,
    /// Where somebody was when they asked for something in the search, which is in front itself.
    asked_from: Option<AnyWindowHandle>,
}

impl Global for Desk {}

pub fn init(cx: &mut App) {
    cx.set_global(Desk::default());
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
        let mains = &mut cx.global_mut::<Desk>().mains;
        mains.retain(|(main, _)| main.window_id() != window);
    })
    .detach();
}

/// The main window that was used last.
fn front(cx: &App) -> Option<(AnyWindowHandle, Entity<Desktop>)> {
    cx.global::<Desk>().mains.iter().rev().find_map(|(window, desktop)| Some((*window, desktop.upgrade()?)))
}

/// A main window says that somebody uses it.
pub fn used(window: WindowId, cx: &mut App) {
    let mains = &mut cx.global_mut::<Desk>().mains;
    if let Some(at) = mains.iter().position(|(main, _)| main.window_id() == window) {
        let main = mains.remove(at);
        mains.push(main);
    }
}

/// Brings the app to the front, whatever is open.
pub fn show(cx: &mut App) {
    match front(cx) {
        Some((window, _)) => show_window(window, cx),
        None => open_main(None, None, cx),
    }
}

/// Opens one more main window.
pub fn open_main(place: Option<Place>, then: Option<Then>, cx: &mut App) {
    let count = cx.global::<Desk>().mains.len();
    // One door is enough.
    if count > 0 && !Account::is_in(cx) {
        return show(cx);
    }
    // The first one is where it was. The others stand a bit aside, so that nobody thinks nothing happened.
    let mut bounds = usual_place(MAIN, size(px(1240.), px(800.)), cx);
    if count > 0 {
        let aside = px(34. * (count as f32));
        if let gpui_kit::WindowBounds::Windowed(bounds) | gpui_kit::WindowBounds::Maximized(bounds) = bounds {
            let origin = gpui_kit::point(bounds.origin.x + aside, bounds.origin.y + aside);
            let moved = gpui_kit::Bounds { origin, size: bounds.size };
            return open_main_at(gpui_kit::WindowBounds::Windowed(moved), false, place, then, cx);
        }
        bounds = usual_place("", size(px(1240.), px(800.)), cx);
    }
    open_main_at(bounds, count == 0, place, then, cx);
}

fn open_main_at(
    bounds: gpui_kit::WindowBounds,
    is_first: bool,
    place: Option<Place>,
    then: Option<Then>,
    cx: &mut App,
) {
    let options = hub_ui::app_window_options(NAME.into(), APP_ID, bounds, size(px(760.), px(520.)));
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| Desktop::new(is_first.then(|| MAIN.into()), place, window, cx))
    });
    cx.spawn(async move |cx| match opening.await {
        Ok((window, desktop)) => cx.update(|cx| {
            cx.global_mut::<Desk>().mains.push((window, desktop.downgrade()));
            show_window(window, cx);
            if let Some(then) = then {
                let _ = window.update(cx, |_, window, cx| then(window, cx));
            }
        }),
        Err(error) => tracing::error!(%error, "the window could not be opened"),
    })
    .detach();
}

/// Says from where the next step is, if that is not the window in front. Holds only for what happens right away.
pub fn asked_from(window: Option<AnyWindowHandle>, cx: &mut App) {
    cx.global_mut::<Desk>().asked_from = window;
    cx.spawn(async move |cx| cx.update(|cx| cx.global_mut::<Desk>().asked_from = None)).detach();
}

/// Leads to something in the window that suits it best: its own if it has one, or else a main window.
fn go(goal: Goal, then: Option<Then>, cx: &mut App) {
    if !Account::is_in(cx) {
        return;
    }
    let place = match goal {
        Goal::Section(id) => SECTIONS.iter().find(|section| section.id == id).map(Place::Section),
        Goal::Screen(id) => Some(Place::Screen(id)),
        Goal::ScreenCalled(name) => {
            Screens::all(cx).read(cx).called(&name).map(|screen| Place::Screen(screen.id))
        }
    };
    let Some(place) = place else { return };
    if let Place::Section(section) = place
        && section.setting
    {
        open_settings(Some(section), cx);
        return;
    }
    // Whoever is in a main window stays there. Otherwise a window that shows it already is right.
    let asked_from = cx.global_mut::<Desk>().asked_from.take().or_else(|| cx.active_window());
    let main = front(cx);
    let in_main = main.as_ref().is_some_and(|(window, _)| asked_from == Some(*window));
    if let Some(own) = own_window(&place.key(), cx).filter(|_| !in_main) {
        show_window(own, cx);
        if let Some(then) = then {
            cx.defer(move |cx| drop(own.update(cx, |_, window, cx| then(window, cx))));
        }
        return;
    }
    let Some((window, desktop)) = main else {
        return open_main(Some(place), then, cx);
    };
    show_window(window, cx);
    // The window may be the one that asks.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            desktop.update(cx, |desktop, cx| desktop.open(place, window, cx));
            if let Some(then) = then {
                then(window, cx);
            }
        });
    });
}

/// Gives a place a window of its own. `at` is where somebody dropped it on the screen.
pub fn open_apart(place: Place, at: Option<gpui_kit::Point<gpui_kit::Pixels>>, cx: &mut App) {
    let (title, width, height): (gpui_kit::SharedString, _, _) = match place {
        Place::Section(section) => (section.name.into(), 1080., 740.),
        Place::Screen(id) => {
            let screens = Screens::all(cx);
            let screen = screens.read(cx).list().iter().find(|screen| screen.id == id).cloned();
            let Some(screen) = screen else { return };
            (screen.name.into(), 760., 680.)
        }
    };
    let what = OwnWindow { least: size(px(520.), px(420.)), ..OwnWindow::new(place.key(), title, width, height) };
    let make = move |window: &mut Window, cx: &mut App| place.page(window, cx);
    match at {
        Some(at) => tear_off(what, at, make, cx),
        None => open_window(what, make, cx),
    }
}

/// Opens the settings, which are a window of their own, at one of them.
pub fn open_settings(section: Option<&'static Section>, cx: &mut App) {
    let shown = own_window(SETTINGS, cx);
    let what = OwnWindow {
        least: size(px(700.), px(480.)),
        ..OwnWindow::new(SETTINGS, "Settings", 980., 700.)
    };
    open_window(what, move |window, cx| hub_app::keep_in(window, cx, |window, cx| Settings::new(section, window, cx)), cx);
    if let (Some(window), Some(section)) = (shown, section) {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                hub_app::keep_in(window, cx, |window, cx| Settings::new(None, window, cx))
                    .update(cx, |settings, cx| settings.open(section, window, cx));
            });
        });
    }
}

/// Which section a window shows, for what depends on where somebody is.
pub fn section_in(window: &Window, cx: &App) -> Option<&'static Section> {
    let id = window.window_handle().window_id();
    if let Some(key) = shown_in(id, cx) {
        let section = key.split(':').next().unwrap_or_default().to_owned();
        return SECTIONS.iter().find(|known| known.id == section);
    }
    let (_, desktop) = cx.global::<Desk>().mains.iter().find(|(main, _)| main.window_id() == id)?;
    match desktop.upgrade()?.read(cx).place(cx)? {
        Place::Section(section) => Some(section),
        Place::Screen(_) => None,
    }
}

/// What this window shows, to give that a window of its own.
pub fn place_in(window: &Window, cx: &App) -> Option<Place> {
    let id = window.window_handle().window_id();
    let (_, desktop) = cx.global::<Desk>().mains.iter().find(|(main, _)| main.window_id() == id)?;
    desktop.upgrade()?.read(cx).place(cx)
}

/// The main window with this id.
pub fn main_window(window: &Window, cx: &App) -> Option<Entity<Desktop>> {
    let id = window.window_handle().window_id();
    let (_, desktop) = cx.global::<Desk>().mains.iter().find(|(main, _)| main.window_id() == id)?;
    desktop.upgrade()
}

/// Somebody came in: starts what every section does in the background, and puts their windows back.
pub fn come_in(cx: &mut App) {
    for section in SECTIONS {
        if let Some(start) = section.start.filter(|_| section.is_for_me(cx)) {
            start(cx);
        }
    }
    let screens = Screens::all(cx);
    let keys = windows_to_reopen(cx);
    cx.global_mut::<Desk>().is_set = true;
    let mut waiting: Vec<Uuid> = Vec::new();
    for key in keys {
        let (id, rest) = key.split_once(':').unwrap_or((&key, ""));
        if key == SETTINGS {
            open_settings(None, cx);
        } else if id == "screen" {
            waiting.extend(rest.parse::<Uuid>().ok());
        } else if let Some(section) = SECTIONS.iter().find(|section| section.id == id && section.is_for_me(cx)) {
            match section.reopen {
                Some(reopen) if !rest.is_empty() => reopen(rest, cx),
                _ => open_apart(Place::Section(section), None, cx),
            }
        }
    }
    // The hub has to say what screens there are first.
    if !waiting.is_empty() {
        cx.observe(&screens, move |screens, cx| {
            let there: Vec<Uuid> = screens.read(cx).list().iter().map(|screen| screen.id).collect();
            for id in waiting.extract_if(.., |id| there.contains(id)).collect::<Vec<_>>() {
                open_apart(Place::Screen(id), None, cx);
            }
        })
        .detach();
    }
}

/// Somebody leaves. Nothing of theirs stays on the screen, in any window, and one window goes back to the door.
/// `ready` is done when they have put their things away.
pub fn leave(arrival: Arrival, ready: Task<()>, cx: &mut App) {
    close_own_windows(cx);
    close_dialogs(cx);
    Account::leave(cx);
    cx.global_mut::<Desk>().is_set = false;
    let Some((stays, desktop)) = front(cx) else {
        // Next time a window opens, it opens at the door.
        ready.detach();
        return;
    };
    for (other, _) in &cx.global::<Desk>().mains.clone() {
        let other = *other;
        if other != stays {
            cx.defer(move |cx| drop(other.update(cx, |_, window, _| window.remove_window())));
        }
    }
    cx.defer(move |cx| {
        let _ = stays.update(cx, |_, window, cx| {
            desktop.update(cx, |desktop, cx| desktop.to_the_door(arrival, ready, window, cx));
        });
    });
}

/// Where everybody lands.
pub fn first_place() -> Place {
    Place::Section(&SECTIONS[0])
}

/// Goes somewhere in this window, if it is a main one.
pub fn open_in(place: Place, window: &mut Window, cx: &mut App) {
    if let Some(desktop) = main_window(window, cx) {
        desktop.update(cx, |desktop, cx| desktop.open(place, window, cx));
    }
}

/// Back to where somebody was in this window, or forward again.
pub fn turn(forward: bool, window: &mut Window, cx: &mut App) {
    if let Some(desktop) = main_window(window, cx) {
        desktop.update(cx, |desktop, cx| desktop.turn(forward, window, cx));
    }
}
