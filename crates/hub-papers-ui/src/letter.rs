//! The letter itself, page by page like on a desk.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Image, ImageFormat, SharedString, div, img, px};
use hub_client::protocol::papers::Page;
use hub_ui::{ActiveStyle, StyledText, motion::Rise};
use uuid::Uuid;

/// Wider than this, lines are hard to follow.
const WIDEST: f32 = 780.;

pub enum Sheet {
    /// With its width divided by its height.
    Picture(Arc<Image>, f32),
    Text(SharedString),
}

impl From<Page> for Sheet {
    fn from(page: Page) -> Self {
        match page {
            Page::Picture { picture, shape } => {
                Self::Picture(Arc::new(Image::from_bytes(ImageFormat::Jpeg, picture.0)), shape)
            }
            Page::Text { text } => Self::Text(text.trim().to_owned().into()),
        }
    }
}

pub fn draw(paper: Uuid, sheets: &[Sheet], cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    if sheets.is_empty() {
        return div()
            .p(px(40.))
            .text_center()
            .text_body(&style)
            .text_color(c.text_secondary)
            .child("The original cannot be shown. It may have been deleted.")
            .into_any_element();
    }
    let sheets = sheets.iter().enumerate().map(|(index, sheet)| {
        let page = div().w_full().max_w(px(WIDEST)).rounded(px(6.)).overflow_hidden().shadow_lg();
        let page = match sheet {
            Sheet::Picture(picture, shape) => page.aspect_ratio(*shape).child(img(picture.clone()).size_full()),
            Sheet::Text(text) => page
                .px(px(44.))
                .py(px(38.))
                .bg(c.flyout)
                .border_1()
                .border_color(c.card_border)
                .text_body(&style)
                .line_height(px(23.))
                .child(text.clone()),
        };
        page.rise(SharedString::from(format!("sheet-{paper}-{index}")), index)
    });
    div().flex().flex_col().items_center().gap(px(20.)).w_full().children(sheets).into_any_element()
}
