//! The menu in the corner of every window: what somebody can do with the window, and with all of them together.

use gpui_kit::{App, Pixels, Point, SharedString, Task, Window};
use hub_app::{
    bring_back, can_bring_back, forget_window_set, gather, is_on_top, new_tab, open_window_set, save_window_set,
    show_twice, shown_in, stay_on_top, tab_count, tab_to_window, window_count, window_sets,
};
use hub_pages_ui::leads;
use hub_ui::{AskName, CAN_STAY_ON_TOP, Icon, Picked, WindowMenu, open_menu, shortcut};

use crate::{commands, desk, search, shortcuts};

type Deed = Box<dyn Fn(&mut Window, &mut App)>;

pub fn init(cx: &mut App) {
    cx.set_global(WindowMenu(open));
}

fn open(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let (is_home, has_home) = (shown_in(id, cx).is_none(), desk::has_home(cx));
    let mut options: Vec<Picked> = Vec::new();
    let mut deeds: Vec<Deed> = Vec::new();
    let mut add = |option: Picked, deed: Deed| {
        options.push(option);
        deeds.push(deed);
    };
    if !is_home {
        let new = Picked::from("New tab").icon(Icon::Add).keys(shortcut("Ctrl+T"));
        if has_home {
            add(Picked::from("Home").icon(Icon::Home).keys(shortcut("Ctrl+1")), Box::new(|_, cx| desk::open_hub(cx)));
        }
        add(if has_home { new.divided() } else { new }, Box::new(new_tab));
        add(Picked::from("Duplicate window").icon(Icon::Window).keys(shortcut("Ctrl+Shift+N")), Box::new(show_twice));
        if tab_count(id, cx) > 1 {
            add(
                Picked::from("Move tab to new window").icon(Icon::Apart).keys(shortcut("Ctrl+Shift+D")),
                Box::new(tab_to_window),
            );
        }
        if CAN_STAY_ON_TOP {
            let words = if is_on_top(id, cx) { "Turn off always on top" } else { "Always on top" };
            add(Picked::from(words).icon(Icon::Named("pin")).keys(shortcut("Ctrl+Shift+P")), Box::new(stay_on_top));
        }
        if window_count(cx) > 1 {
            add(Picked::from("Merge all windows").icon(Icon::Panel), Box::new(gather));
        }
    }
    if can_bring_back(cx) {
        add(
            Picked::from("Reopen closed tab").icon(Icon::Undo).keys(shortcut("Ctrl+Shift+T")).divided(),
            Box::new(|_, cx| bring_back(cx)),
        );
    }
    // Windows that belong together, such as those of the morning.
    let mut is_first = true;
    for name in window_sets(cx) {
        let option = Picked::from(format!("Open “{name}”")).icon(Icon::Named("window-set"));
        add(if is_first { option.divided() } else { option }, Box::new(move |_, cx| open_window_set(&name, cx)));
        is_first = false;
    }
    if window_count(cx) > 0 {
        let option = Picked::from("Save window layout…").icon(Icon::Named("window-set"));
        add(if is_first { option.divided() } else { option }, Box::new(remember));
    }
    if !is_first {
        add(Picked::from("Delete window layout…"), Box::new(move |window, cx| forget(at, window, cx)));
    }
    add(
        Picked::from("Search").icon(Icon::Search).keys(shortcut("Ctrl+K")).divided(),
        Box::new(|_, cx| search::open(cx)),
    );
    add(
        Picked::from("Keyboard shortcuts").icon(Icon::Named("keyboard")).keys(shortcut("Ctrl+/")),
        Box::new(shortcuts::show),
    );
    add(
        Picked::from("Settings").icon(Icon::Settings).keys(shortcut("Ctrl+,")),
        Box::new(|_, cx| leads::open_settings(None, cx)),
    );
    if is_home {
        add(Picked::from("Quit").icon(Icon::Power).divided(), Box::new(|_, cx| commands::quit(cx)));
    }
    open_menu(at, options, move |index, window, cx| deeds[index](window, cx), window, cx);
}

/// Asks for a name for the windows that are open now.
pub fn remember(window: &mut Window, cx: &mut App) {
    let save = |name: String, cx: &mut App| {
        save_window_set(&name, cx);
        Task::ready(Ok(()))
    };
    AskName::new("Save window layout", "Name, such as “Morning”", "Save").ask(save, |(), _, _| {}, window, cx);
}

fn forget(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let sets: Vec<SharedString> = window_sets(cx);
    let options = sets.iter().map(|name| Picked::from(format!("Forget “{name}”")).icon(Icon::Delete)).collect();
    open_menu(at, options, move |index, _, cx| forget_window_set(&sets[index], cx), window, cx);
}
