//! What to do when the app can't connect to the hub. Most of the time, a computer is only turned off. But this is also
//! where somebody looks on the day the hub breaks, and from here everything comes back.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_app::{Account, OfflineHelp};
use hub_client::protocol::Role;
use hub_ui::{ActiveStyle, Button, Card, Icon, StyledText, close_dialog, dialog_buttons, open_dialog, row, row_icon};

use crate::{desk, welcome::Welcome};

pub fn init(cx: &mut App) {
    cx.set_global(OfflineHelp(show));
}

fn show(window: &mut Window, cx: &mut App) {
    open_dialog("Can't connect to your hub", px(540.), |_, cx| cx.new(|_| Help), window, cx);
}

struct Help;

impl Render for Help {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_owner = cx.try_global::<Account>().is_some_and(|account| account.me.role == Role::Owner);
        let restores = is_owner && Welcome::can_make_hub();
        let broken = match restores {
            true => "Restore your home from a backup onto another computer. You need the recovery key.",
            false => "The hub's owner can restore your home from a backup onto another computer.",
        };
        let restore = restores.then(|| {
            Button::new("restore", "Restore").on_click(|_, window, cx| {
                close_dialog(window, cx);
                desk::restore_home(cx);
            })
        });
        let checks = Card::new()
            .flush()
            .child(row(
                row_icon(Icon::Server, cx),
                "The hub",
                "Check that it's turned on and connected to your network.",
                vec![],
                true,
                cx,
            ))
            .child(row(
                row_icon(Icon::Globe, cx),
                "This device",
                "Check that it's online. If you're not at home, an administrator has to turn on remote access.",
                vec![],
                false,
                cx,
            ))
            .child(row(
                row_icon(Icon::History, cx),
                "If the hub is broken or lost",
                broken,
                restore.into_iter().map(IntoElement::into_any_element).collect(),
                false,
                cx,
            ));
        let words = "The app keeps retrying. Until it can connect, you see what's saved on this device.";
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(checks)
            .child(dialog_buttons(
                Button::new("close", "Close").primary().on_click(|_, window, cx| close_dialog(window, cx)),
                div(),
                None,
                cx,
            ))
    }
}
