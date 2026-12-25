//! Shortcuts: how this system writes them, and a dialog to look them up.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, SharedString, Window, div, px};

use crate::{
    dialog::{dialog_content, open_dialog},
    style::{ActiveStyle, StyledText},
};

/// A shortcut with the key that they begin with: Command on a Mac and Ctrl elsewhere.
#[macro_export]
macro_rules! main_key {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

/// How this system writes a shortcut that Windows calls `Ctrl+Shift+N`.
pub fn shortcut(windows: &str) -> String {
    if cfg!(target_os = "macos") {
        let keys = [("Ctrl+", "⌘"), ("Shift+", "⇧"), ("Alt+", "⌥"), ("Enter", "↩"), ("Delete", "⌫")];
        keys.iter().fold(windows.to_owned(), |keys, (windows, mac)| keys.replace(windows, mac))
    } else {
        windows.to_owned()
    }
}

/// Shortcuts that belong together: what each does, and its keys. Keys to press one after the other have a space between
/// them.
pub struct Shortcuts {
    pub name: &'static str,
    pub lines: Vec<(SharedString, String)>,
}

struct List {
    left: Vec<Shortcuts>,
    right: Vec<Shortcuts>,
}

/// Shows them in two columns, which look best when they are about as high as each other.
pub fn show_shortcuts(left: Vec<Shortcuts>, right: Vec<Shortcuts>, window: &mut Window, cx: &mut App) {
    open_dialog("Keyboard shortcuts", px(720.), |_, cx| cx.new(|_| List { left, right }), window, cx);
}

/// Keys as they look on a keyboard, next to each other.
pub fn key_caps(keys: impl IntoIterator<Item = String>, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let cap = |key: String| {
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
    };
    div().flex().flex_none().gap(px(3.)).children(keys.into_iter().map(cap).collect::<Vec<_>>())
}

fn group(group: &Shortcuts, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let lines = group.lines.iter().map(|(what, keys)| {
        let caps = keys.split(' ').map(shortcut).flat_map(|keys| match cfg!(target_os = "macos") {
            true => vec![keys],
            false => keys.split('+').map(str::to_owned).collect(),
        });
        div()
            .flex()
            .items_center()
            .h(px(28.))
            .gap(px(10.))
            .child(div().flex_1().min_w_0().truncate().text_color(c.text_secondary).child(what.clone()))
            .child(key_caps(caps, cx))
    });
    let lines: Vec<_> = lines.collect();
    div().flex().flex_col().gap(px(2.)).child(div().pb(px(4.)).text_strong(&style).child(group.name)).children(lines)
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let column = |groups: &[Shortcuts]| {
            let groups: Vec<_> = groups.iter().map(|one| group(one, cx)).collect();
            div().flex_1().min_w_0().flex().flex_col().gap(px(20.)).children(groups)
        };
        let content = div().flex().gap(px(36.)).text_body(&style).child(column(&self.left)).child(column(&self.right));
        dialog_content(content, window, cx)
    }
}
