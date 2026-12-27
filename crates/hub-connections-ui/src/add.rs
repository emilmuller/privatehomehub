//! The dialog where somebody chooses what to connect. What it takes to connect that is in another one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Context, Entity, Window, div, px};
use hub_app::AnyConnected;
use hub_connectors_ui::{Chosen, Finder};
use hub_ui::{Asked, Button, close_dialog, dialog_buttons, dialog_content, expect_height, open_dialog};

struct Add {
    finder: Entity<Finder>,
    /// The window behind it, where the next dialog opens.
    behind: AnyWindowHandle,
}

pub fn add(kinds: Vec<AnyConnected>, window: &mut Window, cx: &mut App) {
    let behind = window.window_handle();
    let make = move |window: &mut Window, cx: &mut App| {
        let add = cx.new(|cx| Add::new(kinds, behind, window, cx));
        let focus = add.read(cx).finder.read(cx).focus(cx);
        Asked::focused(add, focus)
    };
    // There is a lot to choose from, which it scrolls through where the screen ends.
    expect_height("Add connection", px(1250.), cx);
    open_dialog("Add connection", px(640.), make, window, cx);
}

impl Add {
    fn new(kinds: Vec<AnyConnected>, behind: AnyWindowHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let finder = cx.new(|cx| Finder::for_connections(kinds, window, cx));
        cx.subscribe_in(&finder, window, |this, _, Chosen(hit): &Chosen, window, cx| {
            let (hit, behind) = (hit.clone(), this.behind);
            close_dialog(window, cx);
            cx.defer(move |cx| {
                let _ = behind.update(cx, |_, window, cx| hit.connect(window, cx));
            });
        })
        .detach();
        Self { finder, behind }
    }
}

impl Render for Add {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content(self.finder.clone(), window, cx))
            .child(dialog_buttons(cancel, div(), None, cx))
    }
}
