//! What the pieces of a conversation look like.

use gpui_kit::component::text::TextViewStyle;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, HighlightStyle, Hsla, Overflow, Pixels, StyleRefinement, base, div, px, rems};
use hub_ui::{Style, StyledText, code_colors};

/// For what has to be read letter by letter.
pub fn exact(style: &Style) -> Div {
    div()
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(style.colors.subtle_hover)
        .text_code(style)
        .text_color(style.colors.text_secondary)
}

/// Code inside such a surface, which needs none of its own.
pub fn bare(style: &Style) -> StyleRefinement {
    StyleRefinement::default().m_0().p_0().rounded_none().border_0().bg(gpui_kit::transparent_black()).text_code(style)
}

/// The same, in the colors of its language.
pub fn bare_code(style: &Style) -> TextViewStyle {
    TextViewStyle { highlight_theme: code_colors(style.dark), is_dark: style.dark, ..TextViewStyle::default() }
        .paragraph_gap(rems(0.))
        .code_block(bare(style))
}

pub fn markdown(style: &Style, _: &App) -> TextViewStyle {
    let c = &style.colors;
    let edge = c.control_border;
    let mut code = StyleRefinement::default()
        .mt(px(4.))
        .mb(px(4.))
        .px(px(16.))
        .py(px(14.))
        .rounded(px(14.))
        .border_1()
        .border_color(edge)
        .bg(c.field)
        .text_code(style);
    code.overflow.x = Some(Overflow::Scroll);
    // Not scrollable: gpui-base would paint over the corners then, which shows on glass. Cells wrap instead.
    let table = StyleRefinement::default()
        .mt(px(4.))
        .mb(px(4.))
        .rounded(px(14.))
        .border_1()
        .border_color(edge)
        .bg(c.subtle_hover)
        // More fits next to each other, and nobody reads a table from beginning to end.
        .letters(style.metrics.body);
    let reading = style.metrics.reading.size;
    TextViewStyle { highlight_theme: code_colors(style.dark), is_dark: style.dark, ..TextViewStyle::default() }
        // Clearly more than between two lines, so that each paragraph is seen as one.
        .paragraph_gap(rems(1.))
        .heading_font_size(move |level, _| heading(level, reading))
        .code_block(code)
        .table(table)
        .table_head(
            StyleRefinement::default()
                .bg(gpui_kit::transparent_black())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_secondary),
        )
        .table_cell(StyleRefinement::default().px(px(14.)).py(px(9.)))
        .inline_code(HighlightStyle { background_color: Some(c.subtle_hover), ..Default::default() })
}

/// The same on a ground in the color of the app, where `ink` is the color of words.
pub(crate) fn on_color(style: &Style, ink: Hsla) -> base::TextViewStyle {
    let reading = style.metrics.reading.size;
    base::TextViewStyle::default()
        .with_foreground(ink)
        .with_muted_foreground(ink.opacity(0.75))
        .with_link(ink)
        .with_selection(ink.opacity(0.3))
        .with_code_background(ink.opacity(0.14))
        .with_border(ink.opacity(0.35))
        .with_inline_code(HighlightStyle { background_color: Some(ink.opacity(0.14)), ..Default::default() })
        .with_paragraph_gap(rems(1.))
        .with_heading(move |level| StyleRefinement::default().text_as_large_as(heading(level, reading)))
}

/// Large enough to find the way around by them. There is more room above a heading than below it, so that it belongs to
/// what follows.
fn heading(level: u8, reading: Pixels) -> Pixels {
    match level {
        1 => reading * 1.5,
        2 => reading * 1.25,
        3 => reading * 1.1,
        _ => reading,
    }
}

/// The button that leads to the newest message. It lies over words, so it needs a surface of its own.
pub fn jump(style: &Style) -> StyleRefinement {
    let c = &style.colors;
    StyleRefinement::default().rounded_full().bg(c.flyout).border_1().border_color(c.control_border).shadow_md()
}
