//! Draws what people write. What their signs mean is in `hub-written`.

use std::collections::HashMap;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Entity, HighlightStyle, Hsla, Pixels, Role, StyleRefinement, UnderlineStyle, base::SelectableText,
    div, px,
};
use hub_ui::{ActiveStyle, Icon, Reachable, StyledText, high, on_glass, pt};
pub use hub_written::in_words;
use hub_written::{links, markdown};

use crate::{figures::on_color, hug::hug, look, ready, with_figures};

/// How wide a diagram or a table may be, which fits in every place where people write.
const WIDE: f32 = 576.;

/// What people wrote in one place, such as the messages of a chat, laid out where it is more than plain words.
#[derive(Default)]
pub struct Writings {
    laid: HashMap<u64, Laid>,
    /// As small as the rest of the app, and not larger for reading.
    is_small: bool,
    /// Plain words take no more room than their longest line, and wrap at this.
    hugs: Option<Pixels>,
}

struct Laid {
    text: String,
    /// Nothing for plain words.
    shown: Option<Shown>,
}

struct Shown {
    state: Entity<TextViewState>,
    /// It has a table or a picture in it, which are not made for a colored bubble.
    is_sheet: bool,
    /// Diagrams and tables take the room they get, so this has to give them some.
    width: Option<f32>,
}

impl Writings {
    /// For short things that stand below something else, such as comments.
    pub fn small() -> Self {
        Self { is_small: true, ..Self::default() }
    }

    /// For bubbles, which end where their words end. Plain words wrap at `room`.
    pub fn hug(&mut self, room: Pixels) {
        self.hugs = Some(room);
    }

    /// Draws what somebody wrote, to select, with a button for each page it leads to. `id` stands for the message, or
    /// whatever it is.
    pub fn draw(&mut self, id: u64, text: &str, cx: &mut App) -> AnyElement {
        let style = cx.style();
        let ink = style.colors.text;
        // The color of a link, and those in a table, would be lost there.
        let is_colored = style.colors.are_on_selected();
        if self.laid.get(&id).is_none_or(|laid| laid.text != text) {
            let shown = markdown(text).map(|(markdown, is_sheet)| Shown {
                state: cx.new(|cx| TextViewState::markdown(&ready(&markdown), cx)),
                is_sheet,
                width: width(&markdown),
            });
            self.laid.insert(id, Laid { text: text.to_owned(), shown });
        }
        let letters = if self.is_small { style.for_reading(style.metrics.body) } else { style.metrics.reading };
        let links = links(text);
        let pages: Vec<AnyElement> =
            links.iter().take(3).enumerate().map(|(at, link)| page(at, &text[link.clone()], cx)).collect();
        let words = match self.laid.get(&id).and_then(|laid| laid.shown.as_ref()) {
            Some(Shown { state, is_sheet, width }) => {
                let signs = |ink: Hsla| StyleRefinement::default().text_color(ink.opacity(0.75));
                let plain = |cx: &mut App| {
                    let style = cx.style();
                    let words = with_figures(TextView::new(state)).selectable(true).style(look::markdown(&style, cx));
                    words.list_style(signs(style.colors.text)).letters(letters).text_color(style.colors.text)
                };
                let words = if is_colored && *is_sheet {
                    let sheet = div().mx(px(-9.)).my(px(-3.)).px(px(12.)).py(px(8.)).rounded(px(9.));
                    sheet.bg(style.colors.flyout).child(on_glass(cx, plain)).into_any_element()
                } else if is_colored {
                    let words = on_color(state, ink, &style).selectable(true).list_style(signs(ink));
                    words.letters(letters).text_color(ink).into_any_element()
                } else {
                    plain(cx).into_any_element()
                };
                div().when_some(*width, |this, width| this.w(pt(width)).max_w_full()).child(words).into_any_element()
            }
            None => {
                let shown = HighlightStyle {
                    color: (!is_colored).then_some(style.colors.accent_text),
                    underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
                    ..HighlightStyle::default()
                };
                let words = SelectableText::new(("words", id), text.to_owned())
                    .in_paint_order()
                    .highlights(links.iter().map(|range| (range.clone(), shown)));
                match self.hugs {
                    Some(room) => hug(text.to_owned(), room, words).into_any_element(),
                    None => words.into_any_element(),
                }
            }
        };
        div()
            .font_family(style.reading_font.clone())
            .letters(letters)
            .text_color(ink)
            .child(words)
            .when(!pages.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(6.)).pt(px(7.)).pb(px(3.)).children(pages))
            })
            .into_any_element()
    }
}

/// How much room there has to be for a diagram or a table. A table has a line for each row, and the signs between its
/// columns are about as wide as the room beside them.
fn width(markdown: &str) -> Option<f32> {
    const LETTER: f32 = 10.;
    if markdown.contains("```mermaid") {
        return Some(WIDE);
    }
    let rows = markdown.lines().filter(|line| line.trim_start().starts_with('|'));
    let longest = rows.map(|row| row.chars().count()).max()?;
    Some((longest as f32 * LETTER + 40.).min(WIDE))
}

fn page(index: usize, url: &str, cx: &App) -> AnyElement {
    let style = cx.style();
    let url = url.to_owned();
    let name = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or_default().to_owned();
    div()
        .id(("page", index))
        .role(Role::Link)
        .aria_label(format!("Open {name}"))
        .flex()
        .items_center()
        .gap(px(7.))
        .px(px(10.))
        .h(high(30.))
        .rounded(px(10.))
        .bg(style.colors.control)
        .hover(|this| this.bg(style.colors.control_hover))
        .cursor_pointer()
        .letters(style.metrics.caption)
        .reachable(cx)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        })
        .child(Icon::Globe.size(px(14.)))
        .child(name)
        .into_any_element()
}
