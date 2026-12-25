//! One page takes the place of another, without a moment in which there is none.
//!
//! What a page shows is mostly still on its way when somebody goes there. So the page that was there stays until the next
//! one has what it needs, which takes the hub a few hundredths of a second, and then one becomes the other. A new window
//! waits in the same way before it shows itself, see [`Arrival`]. Every question to the hub says that its answer is on its
//! way, with [`Coming`]. Whatever else a page has to wait for does the same.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    future::poll_fn,
    task::Poll,
    time::{Duration, Instant},
};

use futures::{
    StreamExt,
    channel::{
        mpsc::{UnboundedSender, unbounded},
        oneshot,
    },
    future::{Either, select},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, AsyncApp, Context, Div, ElementId, Global, Hsla, Task, WeakEntity, Window, div,
};

use crate::{
    motion::{TURN, settle},
    style::ActiveStyle,
};

/// After this long, a page that isn't there yet says itself what it's waiting for. Whoever clicks wants an answer.
pub const PATIENCE: Duration = Duration::from_millis(250);
/// What a page draws within this after it came, came with it.
const AT_ONCE: Duration = Duration::from_millis(150);
/// What began longer ago than this, somebody wanted for something else than the next page.
const JUST_NOW: Duration = Duration::from_millis(150);

/// What the pages are waiting for.
struct Waited {
    /// By their number, which says what began first.
    coming: RefCell<BTreeMap<u64, Instant>>,
    next: Cell<u64>,
    /// Whoever waits for some of it.
    places: RefCell<Vec<LookAgain>>,
    is_here: UnboundedSender<u64>,
    _hears: Task<()>,
}

impl Global for Waited {}

type LookAgain = Box<dyn FnOnce(&mut App)>;

pub(crate) fn init(cx: &mut App) {
    let (is_here, mut came) = unbounded();
    let hears = cx.spawn(async move |cx| {
        while let Some(first) = came.next().await {
            let mut here = vec![first];
            while let Ok(another) = came.try_recv() {
                here.push(another);
            }
            // Whoever asked puts the answer in place a few steps later, and may only then ask for more. Until then it
            // still counts as on its way, or a page would be shown in between that has nothing in it yet.
            for _ in 0..4 {
                yield_now().await;
            }
            cx.update(|cx| {
                let waited = cx.global::<Waited>();
                waited.coming.borrow_mut().retain(|number, _| !here.contains(number));
                for look_again in waited.places.take() {
                    look_again(cx);
                }
            });
        }
    });
    let (coming, next, places) = (RefCell::default(), Cell::default(), RefCell::default());
    cx.set_global(Waited { coming, next, places, is_here, _hears: hears });
}

impl Waited {
    /// Whether anything that began with this number or later is still on its way.
    fn has_more(&self, since: u64) -> bool {
        self.coming.borrow().last_key_value().is_some_and(|(last, _)| *last >= since)
    }

    /// The first that belongs to what somebody just did.
    fn just_now(&self) -> u64 {
        let coming = self.coming.borrow();
        coming.iter().find(|(_, began)| began.elapsed() <= JUST_NOW).map_or(self.next.get(), |(number, _)| *number)
    }
}

/// Something that a page needs before it's worth looking at. Keep this until that is there. `online` of `hub-app` does it
/// for every question to the hub.
pub struct Coming {
    number: u64,
    is_here: UnboundedSender<u64>,
}

impl Coming {
    pub fn new(cx: &App) -> Self {
        let waited = cx.global::<Waited>();
        let number = waited.next.get();
        waited.next.set(number + 1);
        waited.coming.borrow_mut().insert(number, Instant::now());
        Self { number, is_here: waited.is_here.clone() }
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        // Only fails while the app ends.
        let _ = self.is_here.unbounded_send(self.number);
    }
}

/// Everything that begins to come from now on, for a window that shows itself when it is there.
pub struct Arrival {
    since: u64,
    began: Instant,
}

impl Arrival {
    pub fn new(cx: &App) -> Self {
        Self { since: cx.global::<Waited>().next.get(), began: Instant::now() }
    }

    /// Waits for it, but not longer than anybody wants to.
    pub async fn complete(self, cx: &AsyncApp) {
        let mut patience = cx.background_executor().timer(PATIENCE);
        // A new window may only ask for something a few steps after it was made.
        for _ in 0..4 {
            yield_now().await;
        }
        loop {
            let more = cx.update(|cx| {
                let waited = cx.global::<Waited>();
                waited.has_more(self.since).then(|| {
                    let (tell, told) = oneshot::channel();
                    waited.places.borrow_mut().push(Box::new(move |_| _ = tell.send(())));
                    told
                })
            });
            let Some(more) = more else { return CAME.set(Some((self.began, Instant::now() + AT_ONCE))) };
            match select(more, patience).await {
                Either::Left((_, rest)) => patience = rest,
                Either::Right(_) => return,
            }
        }
    }
}

/// What is in a place, and what was there before while it goes.
pub struct Turn<W> {
    shown: Visit<W>,
    before: Option<(Visit<W>, f32)>,
    /// What both of them lie on. It's opaque, so that the new page covers the old one as it comes.
    ground: Hsla,
}

#[derive(Clone)]
struct Visit<W> {
    what: W,
    /// Which one it is, so that nothing of one page is taken for a part of another.
    number: usize,
}

struct Place<W> {
    shown: Visit<W>,
    began: Instant,
    before: Option<Visit<W>>,
    next: Option<Next<W>>,
}

struct Next<W> {
    what: W,
    /// The first of what it waits for.
    since: u64,
    began: Instant,
    _patience: Task<()>,
}

/// Shows a page, which fills its place, and turns to it if there was another one.
pub fn turns(id: impl Into<ElementId>, page: impl Into<AnyView>, window: &mut Window, cx: &mut App) -> Div {
    Turn::to(id, page.into(), window, cx).draw(|page| page.clone().into_any_element())
}

impl<W: Clone + PartialEq + 'static> Turn<W> {
    /// `what` says which page belongs here now. Make the page before, so that it's known what it waits for.
    pub fn to(id: impl Into<ElementId>, what: W, window: &mut Window, cx: &mut App) -> Self {
        let first = what.clone();
        let place = window.use_keyed_state(id, cx, |_, _| Place {
            shown: Visit { what: first, number: 0 },
            began: Instant::now(),
            before: None,
            next: None,
        });
        let turn = place.update(cx, |place, cx| place.turn(what, cx));
        if turn.before.is_some() {
            window.request_animation_frame();
        }
        turn
    }

    /// The page that is to be seen, which is not yet the one that somebody wants while that is on its way.
    pub fn shown(&self) -> &W {
        &self.shown.what
    }

    /// Draws the page, and the one before it for as long as that can be seen.
    pub fn draw(self, mut page: impl FnMut(&W) -> AnyElement) -> Div {
        let mut one = |visit: &Visit<W>| div().id(("page", visit.number)).absolute().inset_0().child(page(&visit.what));
        let (part, ground) = (self.before.as_ref().map_or(1., |(_, part)| *part), self.ground);
        // Nobody can press what is about to be gone.
        let before = self.before.map(|(before, _)| one(&before).child(div().absolute().inset_0().occlude()));
        let shown = one(&self.shown).when(part < 1., |this| this.bg(ground).opacity(part));
        div().relative().size_full().children(before).child(shown)
    }
}

impl<W: Clone + PartialEq + 'static> Place<W> {
    fn turn(&mut self, what: W, cx: &mut Context<Self>) -> Turn<W> {
        let (is_other, ground) = (what != self.shown.what, cx.style().colors.pane);
        if !is_other {
            self.next = None;
        } else if let Some(has_all) = self.is_time(&what, cx) {
            let shown = Visit { what, number: self.shown.number + 1 };
            let before = std::mem::replace(&mut self.shown, shown);
            // Where the wallpaper shows through a page, two of them on each other would be darker for a moment.
            self.before = (ground.a >= 1. && !cx.reduce_motion()).then_some(before);
            let now = Instant::now();
            (self.next, self.began) = (None, now);
            CAME.set(has_all.then_some((now, now + AT_ONCE)));
        }
        let gone = self.began.elapsed();
        if gone >= TURN {
            self.before = None;
        }
        let part = settle((gone.as_secs_f32() / TURN.as_secs_f32()).min(1.));
        Turn { shown: self.shown.clone(), before: self.before.clone().map(|before| (before, part)), ground }
    }

    /// Whether to turn to a page now, and if so, whether it has everything or only kept somebody waiting for too long.
    fn is_time(&mut self, what: &W, cx: &mut Context<Self>) -> Option<bool> {
        let waited = cx.global::<Waited>();
        let known = self.next.as_ref().filter(|next| next.what == *what);
        let since = known.map_or_else(|| waited.just_now(), |next| next.since);
        if !waited.has_more(since) {
            return Some(true);
        }
        let this = cx.weak_entity();
        waited.places.borrow_mut().push(Box::new(move |cx| look_again(&this, cx)));
        if let Some(next) = known {
            return (next.began.elapsed() >= PATIENCE).then_some(false);
        }
        let patience = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            cx.update(|cx| look_again(&this, cx));
        });
        self.next = Some(Next { what: what.clone(), since, began: Instant::now(), _patience: patience });
        None
    }
}

/// Lets everything run first that can go on already.
async fn yield_now() {
    let mut has_waited = false;
    poll_fn(|cx| {
        if std::mem::replace(&mut has_waited, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

fn look_again<W: 'static>(place: &WeakEntity<Place<W>>, cx: &mut App) {
    let _ = place.update(cx, |_, cx| cx.notify());
}

thread_local! {
    /// While what began to appear came with a page that had everything.
    static CAME: Cell<Option<(Instant, Instant)>> = const { Cell::new(None) };
}

/// Whether something that takes so long to appear, and is so far, came with a page. The page appears as a whole then, and
/// nothing on it by itself. A page can be drawn again without what is around it, so this goes by the time.
pub(crate) fn came_with_page(takes: Duration, so_far: f32) -> bool {
    let (now, ago) = (Instant::now(), takes.mul_f32(so_far));
    CAME.get().is_some_and(|(from, to)| now.duration_since(from) >= ago && now < to + ago)
}
