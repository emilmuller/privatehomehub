//! What works everywhere in the app, from the keyboard and from menus.

use gpui_kit::{Action, App, KeyBinding, Window, actions};
use hub_app::{
    Account, Print, bring_back, close_tab, close_window, new_tab, next_tab, save_windows, show_twice, stay_on_top,
    tab_to_window, undo,
};
use hub_pages_ui::{dock, leads, sections::creates};
use hub_ui::{cancel, main_key, toggle_list};
use serde::Deserialize;

use crate::{desk, search, shortcuts};

actions!(
    app,
    [
        Search,
        OpenSettings,
        ShowShortcuts,
        OpenHub,
        NewTab,
        CloseTab,
        CloseWindow,
        NextTab,
        TabBefore,
        BringBack,
        Undo,
        ShowTwice,
        TabToWindow,
        StayOnTop,
        Create,
        FullScreen,
        ShowSidebar,
        Quit
    ]
);

/// Opens the page with this number. Where there is Home, that is the first one.
#[derive(Clone, PartialEq, Deserialize, Action)]
#[action(namespace = app, no_json)]
pub struct Go(pub usize);

/// The keys for the pages, in their order.
const PLACES: [&str; 9] = [
    main_key!("1"),
    main_key!("2"),
    main_key!("3"),
    main_key!("4"),
    main_key!("5"),
    main_key!("6"),
    main_key!("7"),
    main_key!("8"),
    main_key!("9"),
];

pub fn init(cx: &mut App) {
    let mut bindings = vec![
        KeyBinding::new(main_key!("k"), Search, None),
        KeyBinding::new(main_key!(","), OpenSettings, None),
        KeyBinding::new(main_key!("/"), ShowShortcuts, None),
        KeyBinding::new("f1", ShowShortcuts, None),
        KeyBinding::new(main_key!("t"), NewTab, None),
        KeyBinding::new(main_key!("w"), CloseTab, None),
        KeyBinding::new(main_key!("shift-w"), CloseWindow, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", TabBefore, None),
        KeyBinding::new(main_key!("shift-t"), BringBack, None),
        KeyBinding::new(main_key!("z"), Undo, None),
        KeyBinding::new(main_key!("shift-n"), ShowTwice, None),
        KeyBinding::new(main_key!("shift-d"), TabToWindow, None),
        KeyBinding::new(main_key!("shift-p"), StayOnTop, None),
        KeyBinding::new(main_key!("n"), Create, None),
        KeyBinding::new(main_key!("p"), Print, None),
        KeyBinding::new("f11", FullScreen, None),
        KeyBinding::new(main_key!("shift-s"), ShowSidebar, None),
        KeyBinding::new(main_key!("q"), Quit, None),
    ];
    bindings.extend(PLACES.iter().zip(0..).map(|(keys, number)| KeyBinding::new(keys, Go(number), None)));
    cx.bind_keys(bindings);

    cx.on_action(|_: &OpenHub, cx| desk::open_hub(cx));
    cx.on_action(|_: &Search, cx| search::open(cx));
    cx.on_action(|_: &OpenSettings, cx| when_in(cx, |cx| leads::open_settings(None, cx)));
    cx.on_action(|_: &BringBack, cx| when_in(cx, bring_back));
    cx.on_action(|_: &Undo, cx| when_in(cx, undo));
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &ShowShortcuts, cx| in_front(cx, shortcuts::show));
    cx.on_action(|_: &NewTab, cx| in_front(cx, new_tab));
    cx.on_action(|_: &CloseTab, cx| in_front(cx, close_tab));
    cx.on_action(|_: &CloseWindow, cx| in_front(cx, close_window));
    cx.on_action(|_: &NextTab, cx| in_front(cx, |window, cx| next_tab(true, window, cx)));
    cx.on_action(|_: &TabBefore, cx| in_front(cx, |window, cx| next_tab(false, window, cx)));
    cx.on_action(|_: &ShowTwice, cx| in_front(cx, show_twice));
    cx.on_action(|_: &TabToWindow, cx| in_front(cx, tab_to_window));
    cx.on_action(|_: &StayOnTop, cx| in_front(cx, stay_on_top));
    cx.on_action(|_: &ShowSidebar, cx| in_front(cx, toggle_list));
    cx.on_action(|_: &FullScreen, cx| in_front(cx, |window, _| window.toggle_fullscreen()));
    // Whatever has a use for Escape keeps it for itself, such as an open menu. Then this never hears of it.
    cx.observe_keystrokes(|event, window, cx| {
        let is_escape = event.keystroke.key == "escape" && !event.keystroke.modifiers.modified();
        if is_escape && event.action.is_none() && !cancel(window, cx) && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    })
    .detach();
    cx.on_action(|_: &Create, cx| {
        in_front(cx, |window, cx| {
            if let Some(create) = leads::section_in(window, cx).and_then(|section| creates(section, cx)) {
                (create.make)(window, cx);
            }
        });
    });
    cx.on_action(|Go(number): &Go, cx| {
        let number = *number;
        when_in(cx, move |cx| match number.checked_sub(dock::first_number(cx)) {
            None => desk::open_hub(cx),
            Some(place) => {
                if let Some(entry) = dock::all(cx).get(place) {
                    leads::open(&entry.key, cx);
                }
            }
        });
    });
}

fn when_in(cx: &mut App, act: impl FnOnce(&mut App)) {
    if Account::is_in(cx) {
        act(cx);
    }
}

/// Does something in the window that is in front. That window may be busy with the key that asked for it, so not yet.
fn in_front(cx: &mut App, act: impl FnOnce(&mut Window, &mut App) + 'static) {
    let Some(front) = cx.active_window() else { return };
    cx.defer(move |cx| drop(front.update(cx, |_, window, cx| act(window, cx))));
}

pub fn quit(cx: &mut App) {
    save_windows(cx);
    cx.quit();
}
