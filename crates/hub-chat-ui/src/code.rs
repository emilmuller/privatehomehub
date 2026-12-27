//! What a step was given and its result, each in the colors of the language it is written in.

use gpui_kit::base::text::{CodeBlock, TextViewStyle};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, ElementId, Window, div, px, rems};
use hub_ui::{ActiveStyle, StyledText};
use hub_views::conversation::code::{Code, Given};

use crate::{json, look};

/// It can be selected, and long lines go on in the next one.
pub fn draw(code: &Code, id: impl Into<ElementId>, cx: &App) -> AnyElement {
    let style = cx.style();
    let ticks = code.text.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1;
    let fence = "`".repeat(ticks);
    let block = format!("{fence}{}\n{}\n{fence}", code.language.as_deref().unwrap_or("text"), code.text);
    // It would only say which language it is.
    let nothing = |_: &CodeBlock, _: &mut Window, _: &mut App| gpui_kit::Empty;
    if code.is_json() {
        let colors = TextViewStyle::from_theme(cx.global::<gpui_kit::base::Theme>());
        let view = gpui_kit::base::TextView::markdown(id, block).selectable(true).code_block_actions(nothing);
        let view = view.style(colors.with_paragraph_gap(rems(0.)).with_code_block(look::bare(&style)));
        return view.shared_code_block_highlighter(json::colors(style.dark)).into_any_element();
    }
    let view = TextView::markdown(id, block).selectable(true).code_block_actions(nothing);
    view.style(look::bare_code(&style)).into_any_element()
}

/// The short values, with their names in front.
pub fn draw_values(given: &Given, cx: &App) -> Option<Div> {
    let style = cx.style();
    let c = &style.colors;
    let one = |(name, value): &(String, String)| {
        div()
            .flex()
            .max_w_full()
            .gap(px(6.))
            .child(div().flex_none().text_color(c.text_tertiary).child(name.clone()))
            .child(div().min_w_0().text_color(c.text).child(value.clone()))
    };
    (!given.values.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(18.))
            .gap_y(px(2.))
            .text_caption(&style)
            .children(given.values.iter().map(one))
    })
}
