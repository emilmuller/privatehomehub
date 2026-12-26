//! Draws a picture from a chat: first its blur, then itself.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, Pixels, Window, div, px};
use hub_client::messenger::Attachment;
use hub_ui::{ActiveStyle, Icon};
use hub_viewer_ui::filling;
use uuid::Uuid;

use crate::pictures::Pictures;

/// How long a picture takes to come out of its blur.
const FADE: f32 = 0.24;

/// Fills whatever it is put in.
pub fn photo(
    chat: Uuid,
    file: &Attachment,
    radius: Pixels,
    pictures: &Entity<Pictures>,
    window: &Window,
    cx: &mut App,
) -> AnyElement {
    let (layers, has_failed) = pictures.update(cx, |pictures, cx| {
        let mut layers = Vec::new();
        if let Some(picture) = pictures.get(chat, file, false, cx) {
            let share = if cx.reduce_motion() { 1. } else { (picture.since.elapsed().as_secs_f32() / FADE).min(1.) };
            layers.push((picture.image, share));
            if share == 1. {
                return (layers, false);
            }
            window.request_animation_frame();
        }
        layers.extend(pictures.glimpse(file).map(|image| (image, 1.)));
        (layers, pictures.has_failed(file))
    });
    let c = &cx.style().colors;
    div()
        .absolute()
        .inset_0()
        .rounded(radius)
        .bg(c.subtle_hover)
        .children(layers.into_iter().rev().map(|(image, share)| filling(image, radius, 1.).opacity(share)))
        .when(has_failed, |this| {
            this.flex().items_center().justify_center().child(Icon::Attach.size(px(24.)).text_color(c.text_tertiary))
        })
        .into_any_element()
}
