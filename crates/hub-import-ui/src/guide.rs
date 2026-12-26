//! How to get things out of another service, step by step.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_import::Guide;
use hub_ui::{ActiveStyle, Button, StyledText, close_dialog, dialog_buttons, dialog_content, open_dialog};

use crate::{importer::ask, steps::steps};

pub fn show(guide: &'static Guide, window: &mut Window, cx: &mut App) {
    open_dialog(guide.name, px(560.), move |_, cx| cx.new(|_| Steps(guide)), window, cx);
}

struct Steps(&'static Guide);

impl Render for Steps {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let guide = self.0;
        let style = cx.style();
        let site = guide.link.map(|link| {
            Button::new("site", "Open website").on_click(move |_, _, cx| cx.open_url(link)).into_any_element()
        });
        let words = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(steps(guide.steps, cx))
            .child(div().text_caption(&style).child(guide.note));
        div().flex().flex_col().gap(px(10.)).child(dialog_content(words, window, cx)).child(dialog_buttons(
            Button::new("choose", "Choose files").primary().on_click(|_, window, cx| {
                close_dialog(window, cx);
                ask(false, window, cx);
            }),
            Button::new("later", "Not now").on_click(|_, window, cx| close_dialog(window, cx)),
            site,
            cx,
        ))
    }
}
