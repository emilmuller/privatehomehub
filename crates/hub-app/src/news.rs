use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use futures::{StreamExt, stream::select};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, Global, Task};
use hub_client::{
    Contact,
    protocol::{Changed, Extent},
};
use hub_tasks::Instant;
use hub_ui::Coming;
use jiff::Timestamp;

use crate::{
    Account, SignedOut, copies_of, faces,
    facts::TheFacts,
    let_go,
    nudge::{clear, hush},
    online::{follow, runtime},
};

/// What changes on the hub, for every page that wants to stay up to date.
pub(crate) struct News(Option<(hub_client::News, Task<()>)>);

impl EventEmitter<Changed> for News {}

/// How old a measured number can be where it is one thing among many, such as a temperature on a page that the assistant
/// made. Those that show the device itself follow its topic, and have it right away.
const MEASURED: Duration = Duration::from_secs(60);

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
        let_go(cx);
        hush(cx);
        crate::own::make(self.me.user_id);
        if let Some(copies) = copies_of(self.me.user_id) {
            self.session = self.session.with_copies(copies);
        }
        let from_hub = {
            let _online = runtime(cx).enter();
            self.session.news()
        };
        let mut stands = from_hub.contact();
        stand(stands, cx);
        cx.set_global(self);
        cx.set_global(SomebodyIsIn(true));
        crate::nudge::enter(cx);
        crate::live::enter(cx);
        let heard = select(from_hub.contacts().map(Heard::Contact), from_hub.changes().map(Heard::Changed));
        let mut heard = follow(cx, heard);
        cx.global::<TheNews>().0.clone().update(cx, |news, cx| {
            let hears = cx.spawn(async move |this, cx| {
                while let Some(heard) = heard.recv().await {
                    let passed_on = this.update(cx, |_, cx| match heard {
                        Heard::Contact(contact) if contact == stands => {}
                        Heard::Contact(contact) => {
                            stands = contact;
                            stand(contact, cx);
                        }
                        Heard::Changed(changed) => cx.emit(changed),
                    });
                    if passed_on.is_err() {
                        return;
                    }
                }
            });
            news.0 = Some((from_hub, hears));
        });
        TheFacts::follow(cx);
        faces::follow(cx);
    }

    /// What the app hears from the hub, over one connection for all its parts. `None` while nobody is signed in.
    pub fn news(cx: &App) -> Option<hub_client::News> {
        cx.global::<TheNews>().0.read(cx).0.as_ref().map(|(news, _)| news.clone())
    }

    /// Stops listening. The rest goes when somebody else enters.
    pub fn leave(cx: &mut App) {
        cx.set_global(SomebodyIsIn(false));
        cx.global::<TheNews>().0.clone().update(cx, |news, _| news.0 = None);
        TheFacts::forget(cx);
        faces::forget(cx);
        let_go(cx);
        clear(cx);
        crate::live::forget(cx);
        crate::dragged::clean();
        crate::undo::forget(cx);
    }
}

enum Heard {
    Contact(Contact),
    Changed(Changed),
}

/// Tells the app how it stands with the hub.
fn stand(contact: Contact, cx: &mut App) {
    let (now, last_heard) = match contact {
        Contact::There => (HubIs::There, None),
        Contact::Away { last_heard } => (HubIs::Away, last_heard),
        Contact::SignedOut => return cx.set_global(SignedOut(true)),
    };
    cx.set_global(LastHeard(last_heard));
    cx.set_global(now);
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

/// The same for a topic that is only known while the app runs, such as a table that the AI has made.
pub fn on_change_of<V: 'static>(
    cx: &mut Context<V>,
    topics: Vec<String>,
    mut then: impl FnMut(&mut V, &mut Context<V>) + 'static,
) {
    on_news(cx, move |this, changed, cx| {
        let topics: Vec<&str> = topics.iter().map(String::as_str).collect();
        if changed.concerns(&topics) {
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
    on_far_reaching(cx, Duration::ZERO, |_, _| true, move |cx| turns.take(cx));
}

/// Runs `then` this long after something has changed that can matter to anything, if the view is still `interested`. All
/// until then are one. If it is only something measured, it can take a minute.
pub(crate) fn on_far_reaching<V: 'static>(
    cx: &mut Context<V>,
    after: Duration,
    interested: impl Fn(&mut V, &Changed) -> bool + 'static,
    then: impl Fn(&mut Context<V>) + 'static,
) {
    let (then, waits) = (Rc::new(then), Waits::default());
    on_news(cx, move |this, changed, cx| {
        let after = match changed.extent() {
            Extent::OnlyItself => return,
            Extent::Measured => MEASURED,
            Extent::Anything => after,
        };
        if !interested(this, changed) {
            return;
        }
        if after.is_zero() {
            waits.0.take();
            return then(cx);
        }
        let then = then.clone();
        waits.ask(after, cx, move |cx| then(cx));
    });
}

/// Something that happens later, and only once, however often somebody asks for it until then.
#[derive(Clone, Default)]
struct Waits(Rc<Cell<Option<(Instant, Task<()>)>>>);

impl Waits {
    fn ask<V: 'static>(&self, after: Duration, cx: &mut Context<V>, then: impl FnOnce(&mut Context<V>) + 'static) {
        let due = Instant::now() + after;
        let before = self.0.take().filter(|(sooner, _)| *sooner <= due);
        let next = before.unwrap_or_else(|| {
            let waits = self.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(after).await;
                // It is this one, which has to go on until it is done.
                if let Some((_, this)) = waits.0.take() {
                    this.detach();
                }
                let _ = this.update(cx, |_, cx| then(cx));
            });
            (due, task)
        });
        self.0.set(Some(next));
    }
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
pub struct Turns<V>(Rc<Turn<V>>);

struct Turn<V> {
    work: RefCell<Work<V>>,
    is_busy: Cell<bool>,
    /// Somebody wanted it while it was being done.
    again: Cell<bool>,
}

type Work<V> = Box<dyn FnMut(&mut V, &mut Context<V>) -> Task<()>>;

impl<V: 'static> Turns<V> {
    /// `work` is done when its task is, so a pause at the end of that keeps the next one away for as long.
    pub fn new(work: impl FnMut(&mut V, &mut Context<V>) -> Task<()> + 'static) -> Self {
        Self(Rc::new(Turn { work: RefCell::new(Box::new(work)), is_busy: Cell::default(), again: Cell::default() }))
    }

    /// Now, or as soon as the last one is done. Everybody who comes in between shares that one.
    pub fn take(&self, cx: &mut Context<V>) {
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
