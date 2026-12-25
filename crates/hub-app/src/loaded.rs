use std::{cell::Cell, future::Future, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Task, Window, div, px};
use hub_client::{Error, Session};
use hub_ui::{Button, Coming, Notice, Tone, progress_ring};

use crate::{
    Account, failure,
    news::{Turns, fetch_again, on_news},
    on_change, online,
};

/// Changes that come so close to each other are one.
const A_MOMENT: Duration = Duration::from_millis(250);
/// For how long it at least looks as if something is fetched again.
const TRYING: Duration = Duration::from_millis(600);

/// Something that comes from the hub.
#[derive(Clone, Default)]
pub enum Loaded<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(SharedString),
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

    /// The same for what may show anything the hub knows, such as a calendar that the AI made. While `any` says so, it is
    /// also fetched again a moment after every other change.
    pub fn follow_closely<V: 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        cx: &mut Context<V>,
        topics: &'static [&'static str],
        place: impl Fn(&mut V) -> &mut Self + Clone + 'static,
        call: impl Fn(Session) -> F + 'static,
        any: impl Fn(&T) -> bool + 'static,
    ) {
        let there = place.clone();
        let fetch = Rc::new(Self::fetcher(place, call));
        fetch(cx);
        let waits = Rc::new(Cell::new(false));
        on_news(cx, move |this, changed, cx| {
            if changed.concerns(topics) {
                return fetch(cx);
            }
            let is_worth_it = !changed.is_sealed() && there(this).ready().is_some_and(&any);
            // Many changes in a row are one.
            if !is_worth_it || waits.replace(true) {
                return;
            }
            let (fetch, waits) = (fetch.clone(), waits.clone());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(A_MOMENT).await;
                waits.set(false);
                let _ = this.update(cx, |_, cx| fetch(cx));
            })
            .detach();
        });
    }

    /// Fetches it and puts it in place every time it is called, for a page that decides itself when that is. While an answer
    /// is on its way, it is not asked for again: that happens once, after it.
    pub fn fetcher<V: 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
        place: impl Fn(&mut V) -> &mut Self + Clone + 'static,
        call: impl Fn(Session) -> F + 'static,
    ) -> impl Fn(&mut Context<V>) + 'static {
        let first = Rc::new(Cell::new(None));
        let coming = first.clone();
        let ask = move |_: &mut V, cx: &mut Context<V>| {
            Self::ask(cx, place.clone(), call(Account::session(cx)), coming.take())
        };
        let (turns, is_new) = (Turns::new(ask), Cell::new(true));
        move |cx| {
            // What is only fetched again keeps nobody waiting.
            if is_new.replace(false) {
                first.set(Some(Coming::new(cx)));
            }
            turns.take(cx);
        }
    }

    /// Fetches it once and puts it in place. What was there stays in view in the meantime, and a failure only replaces
    /// it when there was nothing.
    pub fn fetch<V: 'static>(
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
    ) {
        let coming = Coming::new(cx);
        Self::ask(cx, place, call, Some(coming)).detach();
    }

    fn ask<V: 'static>(
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        coming: Option<Coming>,
    ) -> Task<()> {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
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
            drop(coming);
        })
    }

    pub fn ready_mut(&mut self) -> Option<&mut T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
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
            Self::Failed(words) => could_not_load("Couldn't load this", words.clone()),
        }
    }
}

/// Says that something is not there, and lets people try again. What shows it follows the hub with [`Loaded::follow`] or
/// [`on_change`], because that is what asks again.
pub fn could_not_load(title: impl Into<SharedString>, why: SharedString) -> AnyElement {
    Notice::new(Tone::Critical, title).text(why).child(div().flex().pt(px(8.)).child(TryAgain)).into_any_element()
}

/// The button that has every page fetch what it shows again.
#[derive(IntoElement)]
pub struct TryAgain;

impl RenderOnce for TryAgain {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tries = window.use_keyed_state("tries-again", cx, |_, _| None::<Task<()>>);
        Button::new("try-again", "Try again").busy(tries.read(cx).is_some()).on_click(move |_, _, cx| {
            fetch_again(cx);
            // Without a hub the answer is there at once, and it would look as if nothing had happened.
            tries.update(cx, |tries, cx| {
                *tries = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TRYING).await;
                    let _ = this.update(cx, |this, cx| {
                        *this = None;
                        cx.notify();
                    });
                }));
                cx.notify();
            });
        })
    }
}
