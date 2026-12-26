//! Files of a folder that somebody means in a message: they type @ and a part of the name, and pick one.

use std::{ops::Range, sync::Arc};

use gpui_kit::component::input::{InlineToken, InlineTokenContext, InputContent};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, MouseButton, Pixels, SharedString, Window, deferred, div, px, relative};
use hub_ui::{ActiveStyle, FileIcon, OnGlass, StyledText, glass, high, motion::Appears};
use hub_views::conversation::mention::{in_text, mentioned, split};

use crate::composer::Composer;

const ROW: f32 = 32.;
/// So many files to choose from.
pub const MOST: usize = 8;

/// An @ behind which nothing is certain yet.
pub struct Mention {
    /// Where it stands in the text, with what was typed after it.
    pub range: Range<usize>,
    /// Everything there is, so that the folder is only read once.
    pub files: Arc<Vec<String>>,
    /// What they may mean, the likeliest first.
    pub offers: Vec<String>,
    /// The offer that Enter takes.
    pub at: usize,
}

/// A text from another time, with the files that were mentioned in it and that are still there.
pub fn written(text: &str, is_there: impl Fn(&str) -> bool) -> InputContent {
    let mut content = InputContent::new(text);
    for (range, path) in mentioned(text, is_there) {
        content = content.clone().with_token(range, token(path)).unwrap_or(content);
    }
    content
}

/// What the AI reads.
pub fn token(path: &str) -> InlineToken {
    InlineToken::new(path.to_owned(), in_text(path)).with_label(split(path).1.to_owned())
}

fn icon(path: &str) -> FileIcon {
    if path.ends_with('/') { FileIcon::folder() } else { FileIcon::of(split(path).1) }
}

/// How a file looks in the middle of what somebody writes.
pub fn chip(context: &InlineTokenContext, _: &mut Window, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let token = context.token();
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(context.line_height() - px(2.))
        .max_w(context.available_width())
        .px(px(6.))
        .rounded(px(6.))
        .bg(if context.is_selected() { c.accent.opacity(0.35) } else { c.selected })
        .text_color(c.accent_text)
        .child(icon(token.id()).size(px(14.)))
        .child(div().min_w_0().truncate().child(token.label().clone()))
        .into_any_element()
}

impl Mention {
    pub fn step(&mut self, by: isize) {
        self.at = (self.at as isize + by).rem_euclid(self.offers.len().max(1) as isize) as usize;
    }

    /// Over the field, unless there is no room between the top of the window and `top`, where the text begins.
    pub fn list(&self, top: Pixels, cx: &mut Context<Composer>) -> Option<AnyElement> {
        if self.offers.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows = self.offers.iter().enumerate().map(|(index, path)| {
            let (folder, name) = split(path);
            div()
                .id(("offer", index))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(high(ROW))
                .px(px(10.))
                .rounded(style.metrics.control_radius)
                .when(index == self.at, |this| this.bg(c.subtle_hover))
                .hover(|this| this.bg(c.subtle_hover))
                // Before the field loses the focus.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.mention_offer(index, window, cx);
                    }),
                )
                .child(icon(path).size(px(16.)))
                .child(div().flex_none().max_w(relative(0.7)).truncate().text_body(&style).child(name.to_owned()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_caption(&style)
                        .child(SharedString::from(folder.to_owned())),
                )
        });
        let list = div()
            .occlude()
            .w(px(440.))
            .p(px(4.))
            .rounded(px(12.))
            .on_glass(glass(px(12.)).thick(0.6))
            .children(rows.collect::<Vec<_>>())
            .appears("offers");
        let place = div().absolute().left(px(12.)).max_w_full().child(list);
        let place = match top > px(80.) + high(ROW) * MOST as f32 {
            true => place.bottom(relative(1.)).pb(px(6.)),
            false => place.top(relative(1.)).pt(px(6.)),
        };
        Some(deferred(place).with_priority(1).into_any_element())
    }
}
