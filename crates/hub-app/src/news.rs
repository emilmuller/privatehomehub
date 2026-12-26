use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, Global, Task};
use hub_client::protocol::Changed;
use hub_ui::Coming;
use jiff::Timestamp;

use crate::{Account, SignedOut, copies_of, faces, facts::TheFacts, let_go, nudge::hush, online::follow};

/// What changes on the hub, for every page that wants to stay up to date.
pub(crate) struct News(Option<Task<()>>);

impl EventEmitter<Changed> for News {}

/// Somebody wants what did not load to be fetched again.
struct Again;

impl EventEmitter<Again> for News {}

struct TheNews(Entity<News>);

impl Global for TheNews {}

pub(crate) fn init(cx: &mut App) {
    let news = cx.new(|_| News(None));
    cx.set_global(TheNews(news));
    cx.set_global(HubIs::default());
}

/// Whether the hub answers. It can be switched off, or this computer is somewhere without a way to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubIs {
    #[default]
    There,
    /// The app keeps looking for it, and everything is fetched again when it is back.
    Away,
}

impl Global for HubIs {}

/// From when the newest is that this computer knows, while the hub is away.
struct LastHeard(Option<Timestamp>);

impl Global for LastHeard {}

/// From when the newest is that pages can show, if the hub is away and this computer knows.
pub fn last_heard(cx: &App) -> Option<Timestamp> {
    cx.try_global::<LastHeard>()?.0.filter(|_| *cx.global::<HubIs>() == HubIs::Away)
}

/// Whether somebody is signed in at the moment.
struct SomebodyIsIn(bool);

impl Global for SomebodyIsIn {}

impl Account {
    /// Whether anybody is signed in. What they had open must not be shown any more once they are not.
    pub fn is_in(cx: &App) -> bool {
        cx.try_global::<SomebodyIsIn>().is_some_and(|is_in| is_in.0)
    }

    /// Makes this the account that the app works for, and starts to hear what changes on its hub.
    pub fn enter(mut self, cx: &mut App) {
        let mut changes = follow(cx, self.session.changes_and_silences());
        let_go(cx);
        hush(cx);
        crate::own::make(self.me.user_id);
        if let Some(copies) = copies_of(self.me.user_id) {
            self.session = self.session.with_copies(copies);
        }
        let is_away = self.session.is_silent();
        cx.set_global(LastHeard(self.session.copied_at().filter(|_| is_away)));
        cx.set_global(if is_away { HubIs::Away } else { HubIs::There });
        cx.set_global(self);
        cx.set_global(SomebodyIsIn(true));
        crate::nudge::enter(cx);
        crate::live::enter(cx);
        let news = cx.global::<TheNews>().0.clone();
        news.update(cx, |news, cx| {
            news.0 = Some(cx.spawn(async move |this, cx| {
                while let Some(changed) = changes.recv().await {
                    let heard = this.update(cx, |_, cx| {
                        let now = if changed.is_ok() { HubIs::There } else { HubIs::Away };
                        if *cx.global::<HubIs>() != now {
                            // Until this moment, everything on the screen was as it is on the hub.
                            cx.set_global(LastHeard((now == HubIs::Away).then(Timestamp::now)));
                            cx.set_global(now);
                        }
                        if let Ok(changed) = changed {
                            cx.emit(changed);
                        }
                    });
                    if heard.is_err() {
                        return;
                    }
                }
                // The hub only ends this when it no longer knows this device.
                cx.update(|cx| cx.set_global(SignedOut(true)));
            }));
        });
        TheFacts::follow(cx);
        faces::follow(cx);
    }

    /// Stops listening. The rest goes when somebody else enters.
    pub fn leave(cx: &mut App) {
        cx.set_global(SomebodyIsIn(false));
        cx.global::<TheNews>().0.clone().update(cx, |news, _| news.0 = None);
        TheFacts::forget(cx);
        faces::forget(cx);
        let_go(cx);
        hush(cx);
        crate::live::forget(cx);
        crate::dragged::clean();
        crate::undo::forget(cx);
    }
}

/// Runs `then` every time one of `topics` changes on the hub, for as long as the view is there. For what the calendar
/// and the AI keep, topics are the names of their tables.
///
/// Most pages want [`Loaded::follow`](crate::Loaded::follow), which does this and fetches the thing again.
pub fn on_change<V: 'static>(
    cx: &mut Context<V>,
    topics: &'static [&'static str],
    mut then: impl FnMut(&mut V, &mut Context<V>) + 'static,
) {
    on_news(cx, move |this, changed, cx| {
        if changed.concerns(topics) {
            then(this, cx);
        }
    });
}

/// The same for a view that can show anything the hub knows, so that nobody can say which topics matter to it.
///
/// There can be many such changes, and what has to be worked out again can take a while. So whatever changes before `then`
/// is done waits, and is one change afterwards.
pub fn on_any_change<V: 'static>(cx: &mut Context<V>, then: impl FnMut(&mut V, &mut Context<V>) -> Task<()> + 'static) {
    let turns = Turns::new(then);
    on_news(cx, move |_, changed, cx| {
        if !changed.is_sealed() {
            turns.take(cx);
        }
    });
}

/// Draws the view again every minute, for as long as it is there. How long ago something was has to grow by itself, and
/// things are over at some time without anybody changing them.
pub fn every_minute<V: 'static>(cx: &mut Context<V>) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Does the same thing again and again, but never twice at the same time.
pub(crate) struct Turns<F>(Rc<Turn<F>>);

struct Turn<F> {
    work: RefCell<F>,
    is_busy: Cell<bool>,
    /// Somebody wanted it while it was being done.
    again: Cell<bool>,
}

impl<F> Turns<F> {
    pub(crate) fn new(work: F) -> Self {
        Self(Rc::new(Turn { work: RefCell::new(work), is_busy: Cell::default(), again: Cell::default() }))
    }

    /// Now, or as soon as the last one is done. Everybody who comes in between shares that one.
    pub(crate) fn take<V: 'static>(&self, cx: &mut Context<V>)
    where
        F: FnMut(&mut V, &mut Context<V>) -> Task<()> + 'static,
    {
        if self.0.is_busy.replace(true) {
            return self.0.again.set(true);
        }
        let turn = self.0.clone();
        // The view may only just be in the making, so the question comes a moment later. A page that turns now waits for it
        // already.
        let mut coming = Some(Coming::new(cx));
        cx.spawn(async move |view, cx| {
            while let Ok(work) = view.update(cx, |view, cx| (*turn.work.borrow_mut())(view, cx)) {
                coming.take();
                work.await;
                if !turn.again.take() {
                    break;
                }
            }
            turn.is_busy.set(false);
        })
        .detach();
    }
}

/// Has every page fetch what it shows again, the same way as when the hub was offline and is back.
pub fn fetch_again(cx: &mut App) {
    cx.global::<TheNews>().0.clone().update(cx, |_, cx| {
        cx.emit(Changed::EVERYTHING);
        cx.emit(Again);
    });
}

/// Runs `then` on [`fetch_again`], for what hears about its changes in another way than with [`on_change`].
pub fn on_fetch_again<V: 'static>(cx: &mut Context<V>, mut then: impl FnMut(&mut V, &mut Context<V>) + 'static) {
    let news = cx.global::<TheNews>().0.clone();
    cx.subscribe(&news, move |this, _, _: &Again, cx| then(this, cx)).detach();
}

pub(crate) fn on_news<V: 'static>(
    cx: &mut Context<V>,
    mut then: impl FnMut(&mut V, &Changed, &mut Context<V>) + 'static,
) {
    let news = cx.global::<TheNews>().0.clone();
    cx.subscribe(&news, move |this, _, changed, cx| then(this, changed, cx)).detach();
}
