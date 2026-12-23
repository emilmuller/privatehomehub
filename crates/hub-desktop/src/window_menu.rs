//! The menu in the corner of every window: what somebody can do with the window, and with all of them together.

use gpui_kit::{App, Context, Pixels, Point, SharedString, Window};
use hub_app::{
    bring_back, can_bring_back, forget_window_set, gather, is_on_top, new_tab, open_window_set, save_window_set,
    show_twice, shown_in, stay_on_top, tab_count, tab_to_window, window_count, window_sets,
};
use hub_ui::{CAN_STAY_ON_TOP, Icon, NameForm, Picked, WindowMenu, ask_name, close_dialog, open_menu};

use crate::{
    commands::{self, keys},
    desk, search, shortcuts,
};

type Deed = Box<dyn Fn(&mut Window, &mut App)>;

pub fn init(cx: &mut App) {
    cx.set_global(WindowMenu(open));
}

fn open(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let is_home = shown_in(id, cx).is_none();
    let mut options: Vec<Picked> = Vec::new();
    let mut deeds: Vec<Deed> = Vec::new();
    let mut add = |option: Picked, deed: Deed| {
        options.push(option);
        deeds.push(deed);
    };
    if !is_home {
        add(Picked::from("Home").icon(Icon::Home).keys(keys("Ctrl+1")), Box::new(|_, cx| desk::show_home(cx)));
        add(Picked::from("New tab").icon(Icon::Add).keys(keys("Ctrl+T")).divided(), Box::new(new_tab));
        add(
            Picked::from("Show this twice, side by side").icon(Icon::Window).keys(keys("Ctrl+Shift+N")),
            Box::new(show_twice),
        );
        if tab_count(id, cx) > 1 {
            add(
                Picked::from("Give this tab its own window").icon(Icon::Apart).keys(keys("Ctrl+Shift+D")),
                Box::new(tab_to_window),
            );
        }
        if CAN_STAY_ON_TOP {
            let words = if is_on_top(id, cx) { "No longer keep on top" } else { "Keep on top" };
            add(Picked::from(words).icon(Icon::Named("pin")).keys(keys("Ctrl+Shift+P")), Box::new(stay_on_top));
        }
        if window_count(cx) > 1 {
            add(Picked::from("Put all windows in this one, as tabs").icon(Icon::Panel), Box::new(gather));
        }
    }
    if can_bring_back(cx) {
        add(
            Picked::from("Bring back what was closed").icon(Icon::Undo).keys(keys("Ctrl+Shift+T")).divided(),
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
        let option = Picked::from("Remember these windows…").icon(Icon::Named("window-set"));
        add(if is_first { option.divided() } else { option }, Box::new(remember));
    }
    if !is_first {
        add(Picked::from("Forget windows…"), Box::new(move |window, cx| forget(at, window, cx)));
    }
    add(
        Picked::from("Search everything").icon(Icon::Search).keys(keys("Ctrl+K")).divided(),
        Box::new(|_, cx| search::open(cx)),
    );
    add(Picked::from("Shortcuts").icon(Icon::Named("keyboard")).keys(keys("Ctrl+/")), Box::new(shortcuts::show));
    add(
        Picked::from("Settings").icon(Icon::Settings).keys(keys("Ctrl+,")),
        Box::new(|_, cx| desk::open_settings(None, cx)),
    );
    if is_home {
        add(Picked::from("Close the app").icon(Icon::Power).divided(), Box::new(|_, cx| commands::quit(cx)));
    }
    open_menu(at, options, move |index, window, cx| deeds[index](window, cx), window, cx);
}

/// Asks for a name for the windows that are open now.
pub fn remember(window: &mut Window, cx: &mut App) {
    let form = |window: &mut Window, cx: &mut Context<NameForm>| {
        NameForm::new("What are they for? Such as “Morning”", "Remember", window, cx, |name, window, cx| {
            save_window_set(&name, cx);
            close_dialog(window, cx);
        })
    };
    ask_name("Remember these windows", form, window, cx);
}

fn forget(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let sets: Vec<SharedString> = window_sets(cx);
    let options = sets.iter().map(|name| Picked::from(format!("Forget “{name}”")).icon(Icon::Delete)).collect();
    open_menu(at, options, move |index, _, cx| forget_window_set(&sets[index], cx), window, cx);
}
