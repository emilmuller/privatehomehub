//! Draws what people write. What their signs mean is in `hub-written`.

use std::collections::HashMap;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Entity, HighlightStyle, Hsla, Role, StyleRefinement, UnderlineStyle, base::SelectableText, div, px,
};
use hub_ui::{ActiveStyle, Icon, high, pt};
pub use hub_written::in_words;
use hub_written::{links, markdown};

use crate::{look, ready, with_figures};

/// How wide a diagram may be, which fits in every place where people write.
const WIDE: f32 = 576.;

/// What people wrote in one place, such as the messages of a chat, laid out where it is more than plain words.
#[derive(Default)]
pub struct Writings {
    laid: HashMap<u64, Laid>,
    /// As small as the rest of the app, and not larger for reading.
    is_small: bool,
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
    /// Diagrams take the room they get, so this has to give them some.
    is_wide: bool,
}

impl Writings {
    /// For short things that stand below something else, such as comments.
    pub fn small() -> Self {
        Self { is_small: true, ..Self::default() }
    }

    /// Draws what somebody wrote, to select, with a button for each page it leads to. `id` stands for the message, or whatever it is.
    /// `is_colored` says that it stands on the color of the app.
    pub fn draw(&mut self, id: u64, text: &str, ink: Hsla, is_colored: bool, cx: &mut App) -> AnyElement {
        let style = cx.style();
        if self.laid.get(&id).is_none_or(|laid| laid.text != text) {
            let shown = markdown(text).map(|(markdown, is_sheet)| Shown {
                state: cx.new(|cx| TextViewState::markdown(&ready(&markdown), cx)),
                is_sheet,
                is_wide: text.contains("```mermaid"),
            });
            self.laid.insert(id, Laid { text: text.to_owned(), shown });
        }
        let (size, height) = match self.is_small {
            true => (style.metrics.body, pt(20.)),
            false => (look::text_size(&style), pt(22.)),
        };
        let links = links(text);
        let pages: Vec<AnyElement> =
            links.iter().take(3).enumerate().map(|(at, link)| page(at, &text[link.clone()], ink)).collect();
        let words = match self.laid.get(&id).and_then(|laid| laid.shown.as_ref()) {
            Some(Shown { state, is_sheet, is_wide }) => {
                let is_sheet = *is_sheet && is_colored;
                let ink = if is_sheet { style.colors.text } else { ink };
                let words = with_figures(TextView::new(state))
                    .selectable(true)
                    .style(look::markdown(&style, cx))
                    .text_size(size)
                    .line_height(height)
                    .text_color(ink)
                    .list_style(StyleRefinement::default().text_color(ink.opacity(0.75)));
                let sheet = div()
                    .when(is_sheet, |this| {
                        this.mx(px(-9.)).my(px(-3.)).px(px(12.)).py(px(8.)).rounded(px(9.)).bg(style.colors.flyout)
                    })
                    .child(words);
                div().when(*is_wide, |this| this.w(px(WIDE)).max_w_full()).child(sheet).into_any_element()
            }
            None => {
                let shown = HighlightStyle {
                    underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
                    ..HighlightStyle::default()
                };
                SelectableText::new(("words", id), text.to_owned())
                    .in_paint_order()
                    .highlights(links.iter().map(|range| (range.clone(), shown)))
                    .into_any_element()
            }
        };
        div()
            .text_size(size)
            .line_height(height)
            .text_color(ink)
            .child(words)
            .when(!pages.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(6.)).pt(px(7.)).pb(px(3.)).children(pages))
            })
            .into_any_element()
    }
}

fn page(index: usize, url: &str, ink: Hsla) -> AnyElement {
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
        .bg(ink.opacity(0.09))
        .hover(|this| this.bg(ink.opacity(0.16)))
        .cursor_pointer()
        .text_size(pt(13.))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        })
        .child(Icon::Globe.size(px(14.)))
        .child(name)
        .into_any_element()
}
