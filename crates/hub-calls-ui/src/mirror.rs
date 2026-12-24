//! Somebody as others see them. Their camera is on for as long as this is there.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_calls::{Caller, Place, Preview, Trouble};
use hub_ui::{ActiveStyle, Icon, Link};

use crate::{
    devices::{system_settings, trouble_in_words},
    picture::{Fit, Moving},
};

/// Before this, a camera that is only slow to start looks like one that does not work.
const PATIENCE: Duration = Duration::from_secs(5);

pub struct Mirror {
    moving: Entity<Moving>,
    trouble: Option<Trouble>,
    _preview: Preview,
}

impl Mirror {
    pub fn new(caller: &Caller, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let moving = Moving::new(caller, Place::Preview, window, cx);
        cx.observe(&moving, |_, _, cx| cx.notify()).detach();
        let mut troubles = caller.preview_trouble();
        cx.spawn(async move |this, cx| {
            while troubles.changed().await.is_ok() {
                let trouble = *troubles.borrow_and_update();
                let told = this.update(cx, |this: &mut Self, cx| {
                    this.trouble = trouble;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            _ = this.update(cx, |this: &mut Self, cx| {
                this.trouble = this.trouble.or(Some(Trouble::CameraBusy));
                cx.notify();
            });
        })
        .detach();
        Self { moving, trouble: None, _preview: caller.preview() }
    }
}

impl Render for Mirror {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(12.);
        let picture = self.moving.read(cx).view(Fit::Fill, radius).map(IntoElement::into_any_element);
        let without = picture.is_none().then(|| {
            let icon = Icon::Named(if self.trouble.is_some() { "video-off" } else { "video-call" });
            let words = self.trouble.map_or_else(|| "Starting camera".into(), trouble_in_words);
            let settings = self
                .trouble
                .and_then(system_settings)
                .map(|url| Link::new("allow", "Open Windows settings", move |_, _, cx: &mut App| cx.open_url(url)));
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(px(40.))
                .text_center()
                .text_color(c.text_secondary)
                .child(icon.size(px(32.)))
                .child(words)
                .children(settings)
        });
        div()
            .relative()
            .flex_none()
            .w_full()
            .aspect_ratio(16. / 9.)
            .rounded(radius)
            .overflow_hidden()
            .bg(c.subtle_hover)
            .children(without)
            .children(picture)
    }
}
