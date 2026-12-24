//! How to get things out of another service, step by step.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_import::Guide;
use hub_ui::{ActiveStyle, Button, Icon, StyledText, close_dialog, dialog_buttons, dialog_content, open_dialog};

use crate::importer::ask;

pub fn show(guide: &'static Guide, window: &mut Window, cx: &mut App) {
    open_dialog(guide.name, px(560.), move |_, cx| cx.new(|_| Steps(guide)), window, cx);
}

struct Steps(&'static Guide);

impl Render for Steps {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let guide = self.0;
        let style = cx.style();
        let site = guide.link.map(|link| {
            Button::new("site", "Open website")
                .icon(Icon::Globe)
                .on_click(move |_, _, cx| cx.open_url(link))
                .into_any_element()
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

/// Numbered, one under the other.
pub fn steps(steps: &[&'static str], cx: &App) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let rows = steps.iter().enumerate().map(|(index, step)| {
        let number = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_full()
            .bg(c.selected)
            .text_strong(&style)
            .text_color(c.accent_text)
            .child(SharedString::from((index + 1).to_string()));
        div()
            .flex()
            .gap(px(14.))
            .child(number)
            .child(div().flex_1().min_w_0().pt(px(3.)).text_body(&style).child(*step))
    });
    div().flex().flex_col().gap(px(12.)).children(rows.collect::<Vec<_>>())
}
