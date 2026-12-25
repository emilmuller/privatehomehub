//! All shortcuts, on one page to look them up.

use gpui_kit::{App, Window};
use hub_ui::{Shortcuts, show_shortcuts};

use crate::{anywhere, desk, dock::pinned, sections::creates};

pub fn show(window: &mut Window, cx: &mut App) {
    let mut left = Vec::new();
    if let Some(create) = desk::section_in(window, cx).and_then(|section| creates(section, cx)) {
        left.push(Shortcuts { name: "This page", lines: vec![(create.name.into(), "Ctrl+N".to_owned())] });
    }
    let line = |what: &'static str, keys: &str| (what.into(), keys.to_owned());
    let mut open = vec![line("Home", "Ctrl+1")];
    open.extend(pinned(cx).into_iter().zip(2..=9).map(|(entry, number)| (entry.name, format!("Ctrl+{number}"))));
    left.push(Shortcuts { name: "Go to", lines: open });
    let mut windows = vec![
        line("New tab", "Ctrl+T"),
        line("Next tab", "Ctrl+Tab"),
        line("Close tab", "Ctrl+W"),
        line("Close window", "Ctrl+Shift+W"),
        line("Duplicate window", "Ctrl+Shift+N"),
        line("Move tab to new window", "Ctrl+Shift+D"),
        line("Full screen", "F11"),
        line("Exit full screen", "Esc"),
    ];
    if hub_ui::CAN_STAY_ON_TOP {
        windows.push(line("Always on top", "Ctrl+Shift+P"));
    }
    let mut general = vec![
        line("Search or ask anything", "Ctrl+K"),
        line("Undo", "Ctrl+Z"),
        line("Settings", "Ctrl+,"),
        line("Keyboard shortcuts", "Ctrl+/"),
        line("Reopen closed tab", "Ctrl+Shift+T"),
    ];
    if let Some(keys) = anywhere::name_now(cx) {
        general.insert(1, ("Quick add, from any program".into(), keys));
    }
    let right =
        vec![Shortcuts { name: "Tabs and windows", lines: windows }, Shortcuts { name: "General", lines: general }];
    show_shortcuts(left, right, window, cx);
}
