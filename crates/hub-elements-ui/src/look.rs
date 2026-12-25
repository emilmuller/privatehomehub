//! What the pieces of a conversation look like.

use gpui_kit::component::text::TextViewStyle;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, HighlightStyle, Overflow, Pixels, StyleRefinement, div, px, rems};
use hub_ui::{Style, code_colors, pt};

/// A little larger than elsewhere in the app, because this is for reading.
pub fn text_size(style: &Style) -> Pixels {
    style.metrics.body + px(1.)
}

pub fn line_height(_: &Style) -> Pixels {
    pt(24.)
}

/// For what has to be read letter by letter.
pub fn exact(style: &Style) -> Div {
    div()
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(style.colors.subtle_hover)
        .font_family(style.mono_font.clone())
        .text_size(pt(12.))
        .line_height(pt(18.))
        .text_color(style.colors.text_secondary)
}

/// Code inside such a surface, which needs none of its own.
pub fn bare(style: &Style) -> StyleRefinement {
    StyleRefinement::default()
        .m_0()
        .p_0()
        .rounded_none()
        .border_0()
        .bg(gpui_kit::transparent_black())
        .font_family(style.mono_font.clone())
        .text_size(pt(12.))
        .line_height(pt(18.))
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
        .font_family(style.mono_font.clone())
        .text_size(pt(13.))
        .line_height(pt(20.));
    code.overflow.x = Some(Overflow::Scroll);
    // Not scrollable: gpui-base would paint over the corners then, which shows on glass. Cells wrap instead.
    let table = StyleRefinement::default()
        .mt(px(4.))
        .mb(px(4.))
        .rounded(px(14.))
        .border_1()
        .border_color(edge)
        .bg(c.subtle_hover);
    TextViewStyle { highlight_theme: code_colors(style.dark), is_dark: style.dark, ..TextViewStyle::default() }
        .paragraph_gap(rems(0.8))
        .heading_font_size(|level, base| match level {
            1 => base + px(8.),
            2 => base + px(4.),
            3 => base + px(2.),
            _ => base,
        })
        .code_block(code)
        .table(table)
        .table_head(
            StyleRefinement::default()
                .bg(gpui_kit::transparent_black())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_secondary),
        )
        .table_cell(StyleRefinement::default().px(px(14.)).py(px(9.)))
        .inline_code(HighlightStyle { background_color: Some(c.subtle_pressed), ..Default::default() })
}

/// The button that leads to the newest message. It lies over words, so it needs a surface of its own.
pub fn jump(style: &Style) -> StyleRefinement {
    let c = &style.colors;
    StyleRefinement::default().rounded_full().bg(c.flyout).border_1().border_color(c.control_border).shadow_md()
}
