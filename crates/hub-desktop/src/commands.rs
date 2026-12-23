//! What works everywhere in the app, from the keyboard and from menus.

use gpui_kit::{Action, AnyWindowHandle, App, KeyBinding, Window, actions};
use hub_app::{Account, save_windows, shown_in};
use serde::Deserialize;

use crate::{desk, search, shell::{Place, places}};

actions!(
    app,
    [
        NewMainWindow, Search, OpenSettings, CloseWindow, OpenApart, GoBack, GoForward, Create, FullScreen, Quit,
        ShowApp
    ]
);

/// Goes to the place with this number in the strip.
#[derive(Clone, PartialEq, Deserialize, Action)]
#[action(namespace = app, no_json)]
pub struct Go(pub usize);

/// The keys for the places in the strip, from the top.
const PLACES: [&str; 9] = [
    "secondary-1", "secondary-2", "secondary-3", "secondary-4", "secondary-5", "secondary-6", "secondary-7",
    "secondary-8", "secondary-9",
];

/// How this system writes a shortcut.
pub fn keys(windows: &'static str) -> String {
    if cfg!(target_os = "macos") {
        windows.replace("Ctrl+", "⌘").replace("Shift+", "⇧").replace("Alt+", "⌥")
    } else {
        windows.to_owned()
    }
}

pub fn init(cx: &mut App) {
    let mut bindings = vec![
        KeyBinding::new("secondary-shift-n", NewMainWindow, None),
        KeyBinding::new("secondary-k", Search, None),
        KeyBinding::new("secondary-,", OpenSettings, None),
        KeyBinding::new("secondary-w", CloseWindow, None),
        KeyBinding::new("secondary-shift-o", OpenApart, None),
        KeyBinding::new("alt-left", GoBack, None),
        KeyBinding::new("alt-right", GoForward, None),
        KeyBinding::new("secondary-n", Create, None),
        KeyBinding::new("f11", FullScreen, None),
        KeyBinding::new("secondary-q", Quit, None),
    ];
    bindings.extend(PLACES.iter().zip(1..).map(|(keys, number)| KeyBinding::new(keys, Go(number), None)));
    cx.bind_keys(bindings);

    cx.on_action(|_: &NewMainWindow, cx| desk::open_main(None, None, cx));
    cx.on_action(|_: &ShowApp, cx| desk::show(cx));
    cx.on_action(|_: &Search, cx| search::open(cx));
    cx.on_action(|_: &OpenSettings, cx| {
        if Account::is_in(cx) {
            desk::open_settings(None, cx);
        }
    });
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &CloseWindow, cx| in_front(cx, |_, window, _| window.remove_window()));
    cx.on_action(|_: &FullScreen, cx| in_front(cx, |_, window, _| window.toggle_fullscreen()));
    cx.on_action(|_: &OpenApart, cx| {
        in_front(cx, |_, window, cx| {
            if let Some(place) = desk::place_in(window, cx) {
                desk::open_apart(place, None, cx);
            }
        });
    });
    cx.on_action(|_: &GoBack, cx| in_front(cx, |_, window, cx| desk::turn(false, window, cx)));
    cx.on_action(|_: &GoForward, cx| in_front(cx, |_, window, cx| desk::turn(true, window, cx)));
    cx.on_action(|_: &Create, cx| {
        in_front(cx, |_, window, cx| {
            if let Some(create) = desk::section_in(window, cx).and_then(|section| section.create) {
                (create.make)(window, cx);
            }
        });
    });
    cx.on_action(|Go(number): &Go, cx| {
        let number = *number;
        in_front(cx, move |handle, window, cx| {
            // A window of its own stays what it is.
            if !Account::is_in(cx) || shown_in(handle.window_id(), cx).is_some() {
                return;
            }
            if let Some(section) = places(cx).get(number - 1) {
                desk::open_in(Place::Section(section), window, cx);
            }
        });
    });
}

/// Does something in the window that is in front. That window may be busy with the key that asked for it, so not yet.
fn in_front(cx: &mut App, act: impl FnOnce(AnyWindowHandle, &mut Window, &mut App) + 'static) {
    let Some(front) = cx.active_window() else { return };
    cx.defer(move |cx| drop(front.update(cx, |_, window, cx| act(front, window, cx))));
}

pub fn quit(cx: &mut App) {
    save_windows(cx);
    cx.quit();
}
