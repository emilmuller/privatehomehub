use std::{cell::Cell, future::Future, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, div, px};
use hub_client::{Error, Session};
use hub_ui::{Notice, Tone, progress_ring};

use crate::{Account, failure, on_change, online};

/// Something that comes from the hub.
#[derive(Clone, Default)]
pub enum Loaded<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(SharedString),
}

/// Answers can overtake each other. One that is older than what is shown already is of no use.
#[derive(Default)]
struct Order {
    asked: Cell<u64>,
    answered: Cell<u64>,
}

impl<T: Send + 'static> Loaded<T> {
    /// Fetches it and puts it in place, now and every time one of `topics` changes on the hub, see [`on_change`].
    ///
    /// ```ignore
    /// Loaded::follow(cx, &["entities", "people"], |this: &mut Self| &mut this.people, |session| async move {
    ///     session.people().await
    /// });
    /// ```
    pub fn follow<V: 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        cx: &mut Context<V>,
        topics: &'static [&'static str],
        place: impl Fn(&mut V) -> &mut Self + Clone + 'static,
        call: impl Fn(Session) -> F + 'static,
    ) {
        let fetch = Self::fetcher(place, call);
        fetch(cx);
        on_change(cx, topics, move |_, cx| fetch(cx));
    }

    /// Fetches it and puts it in place every time it is called, for a page that decides itself when that is. An answer
    /// that comes after a newer one does not count.
    pub fn fetcher<V: 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        place: impl Fn(&mut V) -> &mut Self + Clone + 'static,
        call: impl Fn(Session) -> F + 'static,
    ) -> impl Fn(&mut Context<V>) + 'static {
        let order = Rc::new(Order::default());
        move |cx| Self::fetch_in_order(cx, place.clone(), call(Account::session(cx)), order.clone())
    }

    /// Fetches it once and puts it in place. What was there stays in view in the meantime, and a failure only replaces
    /// it when there was nothing.
    pub fn fetch<V: 'static>(
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
    ) {
        Self::fetch_in_order(cx, place, call, Rc::default());
    }

    fn fetch_in_order<V: 'static>(
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        order: Rc<Order>,
    ) {
        let number = order.asked.get() + 1;
        order.asked.set(number);
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if order.answered.replace(number.max(order.answered.get())) > number {
                return;
            }
            let _ = this.update(cx, |this, cx| {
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
            });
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
