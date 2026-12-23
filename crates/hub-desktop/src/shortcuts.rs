//! All shortcuts, on one page to look them up.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_ui::{ActiveStyle, StyledText, dialog_content, open_dialog};

use crate::{commands::keys, desk, sections::places};

type Lines = Vec<(&'static str, String)>;

struct Shortcuts {
    groups: Vec<(&'static str, Lines)>,
}

pub fn show(window: &mut Window, cx: &mut App) {
    let mut groups = Vec::new();
    if let Some(create) = desk::section_in(window, cx).and_then(|section| section.create) {
        groups.push(("Here", vec![(create.name, "Ctrl+N".to_owned())]));
    }
    let line = |what, keys: &str| (what, keys.to_owned());
    let mut open = vec![line("Home", "Ctrl+1")];
    open.extend(places(cx).iter().zip(2..=9).map(|(section, number)| (section.name, format!("Ctrl+{number}"))));
    groups.push(("Open", open));
    let mut windows = vec![
        line("New tab", "Ctrl+T"),
        line("Next tab", "Ctrl+Tab"),
        line("Close the tab", "Ctrl+W"),
        line("Close the window", "Ctrl+Shift+W"),
        line("Show this twice, side by side", "Ctrl+Shift+N"),
        line("Give the tab its own window", "Ctrl+Shift+D"),
        line("Fill the screen", "F11"),
    ];
    if hub_ui::CAN_STAY_ON_TOP {
        windows.push(line("Keep the window on top", "Ctrl+Shift+P"));
    }
    groups.push(("Tabs and windows", windows));
    groups.push((
        "Everywhere",
        vec![
            line("Search everything, or ask", "Ctrl+K"),
            line("Take back what you did last", "Ctrl+Z"),
            line("Settings", "Ctrl+,"),
            line("These shortcuts", "Ctrl+/"),
            line("Bring back what was closed", "Ctrl+Shift+T"),
        ],
    ));
    open_dialog("Shortcuts", px(720.), |_, cx| cx.new(|_| Shortcuts { groups }), window, cx);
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
                        .child(div().flex_1().min_w_0().truncate().text_color(c.text_secondary).child(*what))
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
