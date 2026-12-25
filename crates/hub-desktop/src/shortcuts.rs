//! All shortcuts, on one page to look them up.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_ui::{ActiveStyle, StyledText, dialog_content, open_dialog};

use crate::{commands::keys, desk, dock::pinned, sections::creates};

type Lines = Vec<(SharedString, String)>;

struct Shortcuts {
    groups: Vec<(&'static str, Lines)>,
}

pub fn show(window: &mut Window, cx: &mut App) {
    let mut groups = Vec::new();
    if let Some(create) = desk::section_in(window, cx).and_then(|section| creates(section, cx)) {
        groups.push(("This page", vec![(create.name.into(), "Ctrl+N".to_owned())]));
    }
    let line = |what: &'static str, keys: &str| (what.into(), keys.to_owned());
    let mut open = vec![line("Home", "Ctrl+1")];
    open.extend(pinned(cx).into_iter().zip(2..=9).map(|(entry, number)| (entry.name, format!("Ctrl+{number}"))));
    groups.push(("Go to", open));
    let mut windows = vec![
        line("New tab", "Ctrl+T"),
        line("Next tab", "Ctrl+Tab"),
        line("Close tab", "Ctrl+W"),
        line("Close window", "Ctrl+Shift+W"),
        line("Duplicate window", "Ctrl+Shift+N"),
        line("Move tab to new window", "Ctrl+Shift+D"),
        line("Full screen", "F11"),
    ];
    if hub_ui::CAN_STAY_ON_TOP {
        windows.push(line("Always on top", "Ctrl+Shift+P"));
    }
    groups.push(("Tabs and windows", windows));
    groups.push((
        "General",
        vec![
            line("Search or ask anything", "Ctrl+K"),
            line("Undo", "Ctrl+Z"),
            line("Settings", "Ctrl+,"),
            line("Keyboard shortcuts", "Ctrl+/"),
            line("Reopen closed tab", "Ctrl+Shift+T"),
        ],
    ));
    open_dialog("Keyboard shortcuts", px(720.), |_, cx| cx.new(|_| Shortcuts { groups }), window, cx);
}

impl Render for Shortcuts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let groups = self.groups.iter().map(|(name, lines)| {
            div().flex().flex_col().gap(px(2.)).child(div().pb(px(4.)).text_strong(&style).child(*name)).children(
                lines.iter().map(|(what, shortcut)| {
                    let shortcut = keys(shortcut);
                    let caps: Vec<_> = match cfg!(target_os = "macos") {
                        true => vec![shortcut],
                        false => shortcut.split('+').map(str::to_owned).collect(),
                    };
                    div()
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().truncate().text_color(c.text_secondary).child(what.clone()))
                        .child(div().flex().flex_none().gap(px(3.)).children(caps.into_iter().map(|key| {
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .min_w(px(22.))
                                .h(px(21.))
                                .px(px(6.))
                                .rounded(px(5.))
                                .border_1()
                                .border_color(c.control_border)
                                .bg(c.control)
                                .text_caption(&style)
                                .text_color(c.text)
                                .child(key)
                        })))
                }),
            )
        });
        let mut groups: Vec<_> = groups.collect();
        // Of about the same height: what can be opened, and what can be done with it.
        let right = groups.split_off(groups.len() - 2);
        let content = div()
            .flex()
            .gap(px(36.))
            .text_body(&style)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(20.)).children(groups))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(20.)).children(right));
        dialog_content(content, window, cx)
    }
}
