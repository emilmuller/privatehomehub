//! All shortcuts, on one page to look them up.

use gpui_kit::{App, Window};
use hub_app::SEARCH_ADD_ASK;
use hub_pages_ui::{dock, leads, sections::creates};
use hub_ui::{Shortcuts, show_shortcuts};

use crate::{anywhere, desk};

pub fn show(window: &mut Window, cx: &mut App) {
    let mut left = Vec::new();
    if let Some(create) = leads::section_in(window, cx).and_then(|section| creates(section, cx)) {
        left.push(Shortcuts { name: "This page", lines: vec![(create.name.into(), "Ctrl+N".to_owned())] });
    }
    let line = |what: &'static str, keys: &str| (what.into(), keys.to_owned());
    let mut open = Vec::new();
    if desk::has_home(cx) {
        open.push(line("Home", "Ctrl+1"));
    }
    let first = dock::first_number(cx);
    open.extend(dock::all(cx).into_iter().zip(first..=9).map(|(entry, number)| (entry.name, format!("Ctrl+{number}"))));
    left.push(Shortcuts { name: "Go to", lines: open });
    left.push(Shortcuts {
        name: "In a chat",
        lines: vec![
            line("From the empty message field to the messages", "Up"),
            line("Previous or next message", "Up or Down"),
            line("Reply, react and more", "Enter"),
            line("Back to the message field", "Esc"),
        ],
    });
    let mut windows = vec![
        line("New tab", "Ctrl+T"),
        line("Next tab", "Ctrl+Tab"),
        line("Close tab", "Ctrl+W"),
        line("Close window", "Ctrl+Shift+W"),
        line("Duplicate window", "Ctrl+Shift+N"),
        line("Move tab to new window", "Ctrl+Shift+D"),
        line("Show or hide sidebar", "Ctrl+Shift+S"),
        line("Full screen", "F11"),
        line("Exit full screen", "Esc"),
    ];
    if hub_ui::CAN_STAY_ON_TOP {
        windows.push(line("Always on top", "Ctrl+Shift+P"));
    }
    let mut general = vec![
        line(SEARCH_ADD_ASK, "Ctrl+K"),
        line("Undo", "Ctrl+Z"),
        line("Print", "Ctrl+P"),
        line("Settings", "Ctrl+,"),
        line("Keyboard shortcuts", "Ctrl+/"),
        line("Reopen closed tab", "Ctrl+Shift+T"),
    ];
    if let Some(keys) = anywhere::name_now(cx) {
        general.insert(1, ("Search from any program".into(), keys));
    }
    let right =
        vec![Shortcuts { name: "Tabs and windows", lines: windows }, Shortcuts { name: "General", lines: general }];
    show_shortcuts(left, right, window, cx);
}
