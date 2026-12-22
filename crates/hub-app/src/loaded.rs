use std::future::Future;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, div, px};
use hub_client::Error;
use hub_ui::{Notice, Tone, progress_ring};

use crate::{failure, online};

/// Something that comes from the hub.
#[derive(Default)]
pub enum Loaded<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(SharedString),
}

impl<T: Send + 'static> Loaded<T> {
    /// Fetches it and puts it in place. What was there stays in view in the meantime, and a failure only replaces
    /// it when there was nothing.
    pub fn fetch<V: 'static>(
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
    ) {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(value) => *place(this) = Self::Ready(value),
                    Err(error) => {
                        let words = failure(&error, cx);
                        let place = place(this);
                        if !matches!(place, Self::Ready(_)) {
                            *place = Self::Failed(words);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    /// Draws it once it is there, and what is going on until then.
    pub fn show(&self, cx: &App, draw: impl FnOnce(&T) -> AnyElement) -> AnyElement {
        match self {
            Self::Ready(value) => draw(value),
            Self::Loading => div()
                .flex()
                .justify_center()
                .py(px(32.))
                .child(progress_ring("loading", px(28.), cx))
                .into_any_element(),
            Self::Failed(words) => {
                Notice::new(Tone::Critical, "This could not be loaded").text(words.clone()).into_any_element()
            }
        }
    }
}
