//! One page takes the place of another, without a moment in which there is none.
//!
//! What a page shows is mostly still on its way when somebody goes there. So the page that was there stays until the next
//! one has what it needs, which takes the hub a few hundredths of a second, and then one becomes the other. Whatever a page
//! has to wait for says so with [`Coming`].

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    time::{Duration, Instant},
};

use futures::{
    StreamExt,
    channel::mpsc::{UnboundedSender, unbounded},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, Bounds, Context, Div, ElementId, Global, GlobalElementId, Hsla, InspectorElementId,
    LayoutId, Pixels, Task, WeakEntity, Window, div,
};

use crate::{
    motion::{TURN, settle},
    style::ActiveStyle,
};

/// After this long, a page that isn't there yet says itself what it's waiting for. Whoever clicks wants an answer.
pub const PATIENCE: Duration = Duration::from_millis(250);
/// Longer than anything on a page takes to appear.
const CALM: Duration = Duration::from_millis(800);

/// What the pages are waiting for.
struct Waited {
    /// By their number, which says what began first.
    coming: Rc<RefCell<BTreeSet<u64>>>,
    next: u64,
    /// The places that wait for some of it.
    places: Vec<LookAgain>,
    is_here: UnboundedSender<()>,
    _hears: Task<()>,
}

impl Global for Waited {}

type LookAgain = Box<dyn FnOnce(&mut App)>;

pub(crate) fn init(cx: &mut App) {
    let (is_here, mut came) = unbounded();
    let hears = cx.spawn(async move |cx| {
        while came.next().await.is_some() {
            cx.update(|cx| {
                for look_again in std::mem::take(&mut cx.global_mut::<Waited>().places) {
                    look_again(cx);
                }
            });
        }
    });
    cx.set_global(Waited { coming: Rc::default(), next: 0, places: Vec::new(), is_here, _hears: hears });
}

/// Something that a page needs before it's worth looking at. Keep this until that is there.
pub struct Coming {
    number: u64,
    all: Rc<RefCell<BTreeSet<u64>>>,
    is_here: UnboundedSender<()>,
}

impl Coming {
    pub fn new(cx: &mut App) -> Self {
        let waited = cx.global_mut::<Waited>();
        let number = waited.next;
        waited.next += 1;
        waited.coming.borrow_mut().insert(number);
        Self { number, all: waited.coming.clone(), is_here: waited.is_here.clone() }
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        self.all.borrow_mut().remove(&self.number);
        // Only fails while the app ends.
        let _ = self.is_here.unbounded_send(());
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
    /// It came with everything on it. So it's all there at once, and nothing appears piece by piece.
    is_calm: bool,
}

struct Place<W> {
    shown: Visit<W>,
    began: Instant,
    before: Option<Visit<W>>,
    next: Option<Next<W>>,
    /// What began to come before this has nothing to do with the next page.
    since: u64,
}

struct Next<W> {
    what: W,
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
            shown: Visit { what: first, number: 0, is_calm: false },
            began: Instant::now(),
            before: None,
            next: None,
            since: 0,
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
        let mut one = |visit: &Visit<W>| {
            let page = calmly(visit.is_calm, || page(&visit.what));
            let page = Calm { inside: page, is_calm: visit.is_calm };
            div().id(("page", visit.number)).absolute().inset_0().child(page)
        };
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
            let shown = Visit { what, number: self.shown.number + 1, is_calm: has_all };
            let before = std::mem::replace(&mut self.shown, shown);
            // Where the wallpaper shows through a page, two of them on each other would be darker for a moment.
            self.before = (ground.a >= 1. && !cx.reduce_motion()).then_some(before);
            (self.next, self.began) = (None, Instant::now());
        }
        if self.next.is_none() {
            self.since = cx.global::<Waited>().next;
        }
        let gone = self.began.elapsed();
        self.shown.is_calm &= gone < CALM;
        if gone >= TURN {
            self.before = None;
        }
        let part = settle((gone.as_secs_f32() / TURN.as_secs_f32()).min(1.));
        Turn { shown: self.shown.clone(), before: self.before.clone().map(|before| (before, part)), ground }
    }

    /// Whether to turn to a page now, and if so, whether it has everything or only kept somebody waiting for too long.
    fn is_time(&mut self, what: &W, cx: &mut Context<Self>) -> Option<bool> {
        let (since, this) = (self.since, cx.weak_entity());
        let waited = cx.global_mut::<Waited>();
        if waited.coming.borrow().last().is_none_or(|last| *last < since) {
            return Some(true);
        }
        waited.places.push(Box::new(move |cx| look_again(&this, cx)));
        if let Some(next) = self.next.as_ref().filter(|next| next.what == *what) {
            return (next.began.elapsed() >= PATIENCE).then_some(false);
        }
        let patience = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            cx.update(|cx| look_again(&this, cx));
        });
        self.next = Some(Next { what: what.clone(), began: Instant::now(), _patience: patience });
        None
    }
}

fn look_again<W: 'static>(place: &WeakEntity<Place<W>>, cx: &mut App) {
    let _ = place.update(cx, |_, cx| cx.notify());
}

thread_local! {
    static IS_CALM: Cell<bool> = const { Cell::new(false) };
}

/// Whether what is drawn right now belongs to a page that came as a whole. Then nothing on it appears by itself.
pub(crate) fn is_calm() -> bool {
    IS_CALM.get()
}

fn calmly<T>(is_calm: bool, draw: impl FnOnce() -> T) -> T {
    let before = IS_CALM.replace(is_calm);
    let drawn = draw();
    IS_CALM.set(before);
    drawn
}

/// Views and the rows of long lists are only made while they are laid out, and they have to know as well.
struct Calm {
    inside: AnyElement,
    is_calm: bool,
}

impl Element for Calm {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (calmly(self.is_calm, || self.inside.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        calmly(self.is_calm, || self.inside.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inside.paint(window, cx);
    }
}
