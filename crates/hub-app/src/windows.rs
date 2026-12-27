//! Windows, and the tabs in them. Anything can be shown in one: a section, a chat, a folder, a photo. They come back as
//! they were, also after the app was closed, and they close when whoever opened them leaves.
//!
//! What is shown is a [`Thing`]. Its key is enough to make it again, so a tab can go to another window, a window can be
//! opened twice, and all of them can be remembered.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs, io,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, Bounds, Context, DispatchPhase, Empty, Entity, FocusHandle, Global, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Role, ScrollHandle,
    SharedString, Size, Subscription, Task, Window, WindowBounds, WindowId, WindowOptions, canvas, div, point, px,
    size,
};
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, Arranged, Arrival, Button, Faces, Follows, Icon, IconLook, Link, OnGlass, Picked, Reachable, Sign,
    Style, StyledText, app_window_options, before_closing, forget_window, glass, glides, ground, high, keep_on_top,
    mark_windows, menu_layer, open_menu, progress_ring, set_arranged, set_corner, set_rail, set_tabs, set_title,
    set_window_emoji, set_window_face, set_window_icon, show_window_menu, smooth, turns,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Account, HubIs, in_use::notice_use, kept, last_heard, taskbar, test_account, undo, words};

/// How the system knows the app. One that keeps its files apart from the real one is another app to it, so that trying
/// things out changes nothing about what somebody pinned or allowed.
pub fn app_id() -> &'static str {
    if is_test_copy() { "PrivateHomeHub.Test" } else { "PrivateHomeHub" }
}

/// Whether this app keeps its files apart from the real one, to try things out.
pub fn is_test_copy() -> bool {
    std::env::var_os("HOMEHUB_APP_DATA").is_some() || test_account().is_some()
}

/// Several copies of the app may run on a computer where somebody lives with one of them, so the others say what they
/// are. `HOMEHUB_MARK` is what they say instead, and nothing if it is `off`.
fn mark() -> Option<SharedString> {
    match std::env::var("HOMEHUB_MARK") {
        Ok(mark) => (mark != "off").then(|| mark.into()),
        Err(_) => (cfg!(target_os = "windows") && is_test_copy()).then(|| "Test copy".into()),
    }
}

/// How high a tab is, at the usual text size.
const TAB: f32 = 28.;
/// How many closed tabs and windows can come back.
const CLOSED: usize = 20;
/// How long a window has not moved when it has found its place.
const SETTLED: Duration = Duration::from_millis(200);

type Make = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;
/// Says how a home has arranged the page that this is.
type HowArranged = fn(&AnyView, &App) -> Option<Entity<Arranged>>;
type Then = Box<dyn FnOnce(&mut Window, &mut App)>;
/// Asks somebody before a page goes, and calls what it is given if it can.
pub type Asks = Rc<dyn Fn(Then, &mut Window, &mut App)>;

/// The name under which the place of all windows is remembered that somebody looks at something in.
const LOOKED_AT: &str = "looked at";

/// How something is looked at, see [`Thing::to_look_at`].
#[derive(Clone)]
struct Look {
    among: SharedString,
    /// The next one doesn't take its place.
    stays: bool,
    whole_screen: bool,
}

impl Look {
    /// Whether somebody who wants this has it already where the same thing is looked at like `other`.
    fn is_done_by(&self, other: &Self) -> bool {
        !self.whole_screen && (self.among.is_empty() || self.among == other.among)
    }
}

/// Something that a window or a tab can show.
#[derive(Clone)]
pub struct Thing {
    /// What it is, such as `messages:<id>`. What stands before the colon is the id of a section, whose
    /// [`things`](crate::Section::things) makes it again from the rest.
    pub key: SharedString,
    pub title: SharedString,
    pub sign: Sign,
    /// How large its window is the first time.
    pub size: Size<Pixels>,
    pub least: Size<Pixels>,
    /// The page of a whole section, where it can show anything it has.
    whole: bool,
    /// See [`Thing::comes_back`].
    comes_back: bool,
    look: Option<Look>,
    /// What a list takes on its left that is not part of the page, see [`set_rail`].
    rail: f32,
    how_arranged: Option<HowArranged>,
    make: Make,
}

impl Thing {
    /// `make` may run again for the same thing, in another window.
    pub fn new<V: Into<AnyView>>(
        key: impl Into<SharedString>,
        title: impl Into<SharedString>,
        sign: impl Into<Sign>,
        (width, height): (f32, f32),
        make: impl Fn(&mut Window, &mut App) -> V + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            sign: sign.into(),
            size: size(px(width), px(height)),
            least: size(px(340.), px(300.)),
            whole: false,
            comes_back: false,
            look: None,
            rail: 0.,
            how_arranged: None,
            make: Rc::new(move |window, cx| make(window, cx).into()),
        }
    }

    pub fn least(mut self, width: f32, height: f32) -> Self {
        self.least = size(px(width), px(height));
        self
    }

    pub fn rail(mut self, usual: f32) -> Self {
        self.rail = usual;
        self
    }

    /// For a page that homes can arrange, see [`set_arranged`].
    pub fn arranged(mut self, how: HowArranged) -> Self {
        self.how_arranged = Some(how);
        self
    }

    pub fn whole(mut self) -> Self {
        self.whole = true;
        self
    }

    /// For the page of a whole section that people want to find as they left it, also after they closed its window. What
    /// it says to [`InTab::shows`] is what they left.
    pub fn comes_back(mut self) -> Self {
        self.comes_back = true;
        self
    }

    /// For one of many that people look at one after the other, such as a photo. It has a large window of its own, so
    /// that closing it leaves everything else as it was. The next one of its section that somebody [`show`]s takes its
    /// place there. `among` says where it comes from: next to a photo in an album are others than next to the same one in
    /// a search. It is empty if that makes no difference.
    pub fn to_look_at(mut self, among: impl Into<SharedString>) -> Self {
        self.look = Some(Look { among: among.into(), stays: false, whole_screen: false });
        self
    }

    /// For something [`to_look_at`](Self::to_look_at) with nothing around it, such as a slideshow.
    pub fn on_whole_screen(mut self) -> Self {
        if let Some(look) = &mut self.look {
            look.whole_screen = true;
        }
        self
    }

    /// The name under which its place on the screen is remembered. A whole section has one place, whatever it shows, and
    /// so has everything of one kind.
    fn place_name(&self, shown: &str) -> String {
        match (&self.look, self.whole) {
            (Some(_), _) => LOOKED_AT,
            (None, true) => section_of(shown),
            (None, false) => kind(shown),
        }
        .to_owned()
    }

    /// While its window opens, it is known by this. That of a whole section can turn to anything else in it, and so can one
    /// for looking at things.
    fn opens_as(&self) -> SharedString {
        match (&self.look, self.whole) {
            (Some(_), _) => format!("{LOOKED_AT} in {}", section_of(&self.key)).into(),
            (None, true) => section_of(&self.key).to_owned().into(),
            (None, false) => self.key.clone(),
        }
    }
}

/// Makes the thing with this key. The app knows all sections and sets this.
pub struct Things(pub fn(&str, &mut App) -> Option<Thing>);

impl Global for Things {}

pub fn thing(key: &str, cx: &mut App) -> Option<Thing> {
    let make = cx.try_global::<Things>()?.0;
    make(key, cx)
}

/// Whether a window is one of those that others open beside. The door is not, once it is about to close.
pub fn count_window(window: AnyWindowHandle, counts: bool, cx: &mut App) {
    let used = &mut cx.global_mut::<Open>().used;
    used.retain(|other| *other != window);
    if counts {
        used.push(window);
    }
}

/// Where a window is on the screen.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Place {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Place {
    /// `None` on the whole screen, where nobody wants the next one to begin.
    fn of(window: &Window) -> Option<Self> {
        // The bounds don't say so on X11.
        if window.is_fullscreen() {
            return None;
        }
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(_) => return None,
        };
        Some(Self {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            maximized,
        })
    }

    /// Where that is now, if it still is on a screen. Screens come and go.
    fn bounds(self, cx: &App) -> Option<WindowBounds> {
        let bounds = Bounds { origin: point(px(self.x), px(self.y)), size: size(px(self.width), px(self.height)) };
        // Enough of the title bar has to be there to grab it.
        let grip = Bounds { origin: bounds.origin, size: size(bounds.size.width, px(40.)) };
        let is_there = cx.displays().iter().any(|display| {
            let seen = display.visible_bounds().intersect(&grip);
            seen.size.width > px(120.) && seen.size.height > px(20.)
        });
        is_there.then_some(if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        })
    }
}

/// A window as it was, to open it again.
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    tabs: Vec<String>,
    active: usize,
    place: Option<Place>,
    #[serde(default)]
    on_top: bool,
    /// Which tabs have the page of a whole section, such as Files, and not only what it shows there, such as a folder.
    #[serde(default)]
    whole: Vec<usize>,
}

/// Windows that somebody wants to have open together, such as in the morning.
#[derive(Clone, Serialize, Deserialize)]
struct Set {
    name: String,
    windows: Vec<Saved>,
}

/// Where windows were, and which ones to open again.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Places {
    /// By kind, for the next one of it.
    windows: BTreeMap<String, Place>,
    /// By person, because others may use the same computer.
    open: HashMap<Uuid, Vec<Saved>>,
    /// Who had the start window open as well.
    with_start: HashSet<Uuid>,
    /// What the page of a section showed last, by its id. For those that open there again.
    left: HashMap<Uuid, BTreeMap<String, String>>,
    sets: HashMap<Uuid, Vec<Set>>,
    sides: HashMap<String, f32>,
    /// The kinds of windows whose list somebody has hidden, for the next one of them.
    without_list: BTreeSet<String>,
    #[serde(skip)]
    saving: Option<Task<()>>,
    /// What somebody had open, if that is still to come back.
    #[serde(skip)]
    waiting: Option<Vec<Saved>>,
}

impl Global for Places {}

/// The keys of the tabs in a window.
struct Shows {
    keys: Vec<SharedString>,
    active: usize,
    /// Whether the active one is the page of a whole section, and not only one thing of it.
    whole: bool,
}

/// What somebody sees in a window.
#[derive(Clone)]
pub(crate) struct Seen {
    pub key: SharedString,
    /// See [`Shows::whole`].
    pub whole: bool,
}

/// Set whenever that changes, for whoever wants to know.
struct Shown;

impl Global for Shown {}

/// Every window with things in it.
#[derive(Default)]
struct Open {
    windows: Vec<(AnyWindowHandle, Entity<HubWindow>)>,
    /// What is in them. Pages ask for it while their window is busy.
    shows: HashMap<WindowId, Shows>,
    /// What is opening at this very moment, and what happens as soon as it is there.
    opening: HashMap<SharedString, Vec<Then>>,
    /// How many times somebody gets many windows back right now.
    returning: usize,
    /// Those of them that are not there yet. Whoever closes the app now still has them the next time.
    coming: Vec<Rc<Saved>>,
    /// The last one at the end.
    closed: Vec<Saved>,
    /// All windows that something can be dropped on, the one that was used last at the end.
    used: Vec<AnyWindowHandle>,
    /// Where somebody did something last. Unlike the others, it can also be a widget.
    here: Option<WindowId>,
    /// The one with all apps, where there is no Home.
    start: Option<WindowId>,
    /// The tab that somebody is dragging.
    dragged: Option<(WindowId, usize)>,
    /// Where it is, if that is not the window it comes from.
    over: Option<AnyWindowHandle>,
}

impl Global for Open {}

pub(crate) fn init(cx: &mut App) {
    if let Some(mark) = mark() {
        mark_windows(mark);
    }
    let read = || serde_json::from_slice::<Places>(&fs::read(file()?).ok()?).ok();
    let places = read().unwrap_or_default();
    cx.set_global(hub_ui::KnownSides(places.sides.clone()));
    cx.set_global(places);
    cx.set_global(Open::default());
    cx.set_global(Shown);
    cx.on_window_closed(|cx, id| {
        forget_window(id, cx);
        kept::window_closed(id, cx);
        let open = cx.global_mut::<Open>();
        let had_windows = !open.used.is_empty();
        open.used.retain(|window| window.window_id() != id);
        let was_last = had_windows && open.used.is_empty();
        open.shows.remove(&id);
        open.here.take_if(|here| *here == id);
        let was_start = open.start.take_if(|start| *start == id).is_some();
        undo::window_closed(id, cx);
        cx.set_global(Shown);
        if was_start {
            save_soon(cx);
        }
        if was_last {
            cx.set_global(NoneLeft);
        }
        let open = cx.global_mut::<Open>();
        if let Some(at) = open.windows.iter().position(|(window, _)| window.window_id() == id) {
            let (_, view) = open.windows.remove(at);
            if Account::is_in(cx) {
                let saved = view.read(cx).saved();
                was_closed(saved, cx);
                save_soon(cx);
            }
        }
    })
    .detach();
}

/// Notes which window was used last, for as long as what it returns is there.
pub fn follow_window<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Subscription {
    let handle = window.window_handle();
    cx.global_mut::<Open>().used.push(handle);
    cx.set_global(Shown);
    cx.observe_window_activation(window, move |_, window, cx| {
        if window.is_window_active() {
            note_use(window, cx);
            let used = &mut cx.global_mut::<Open>().used;
            // One that does not count any more stays out, see `count_window`.
            if let Some(at) = used.iter().position(|other| *other == handle) {
                used.remove(at);
                used.push(handle);
            }
        }
    })
}

/// The same for the start window. It has the numbers of all apps, as Home does, and nothing else of that.
pub fn follow_start_window<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Subscription {
    cx.global_mut::<Open>().start = Some(window.window_handle().window_id());
    save_soon(cx);
    follow_window(window, cx)
}

/// Whether this person had the start window open when they closed the app.
pub fn had_start_window(cx: &App) -> bool {
    cx.global::<Places>().with_start.contains(&cx.global::<Account>().me.user_id)
}

fn was_closed(saved: Saved, cx: &mut App) {
    let closed = &mut cx.global_mut::<Open>().closed;
    if !saved.tabs.is_empty() {
        closed.push(saved);
        if closed.len() > CLOSED {
            closed.remove(0);
        }
    }
}

/// Things of one kind open at the same size.
fn kind(key: &str) -> &str {
    key.find(':').map_or(key, |colon| &key[..=colon])
}

/// Where a window with this name was last, or else in the middle.
pub fn usual_place(name: &str, usual: Size<Pixels>, cx: &App) -> WindowBounds {
    known_place(name, cx).unwrap_or_else(|| {
        let room = cx.primary_display().map_or(usual, |display| display.visible_bounds().size);
        let fits = size(usual.width.min(room.width - px(40.)), usual.height.min(room.height - px(40.)));
        WindowBounds::Windowed(Bounds::centered(None, fits, cx))
    })
}

/// Where a window with this name was last, if that is still on a screen.
pub fn known_place(name: &str, cx: &App) -> Option<WindowBounds> {
    cx.global::<Places>().windows.get(name).copied()?.bounds(cx)
}

/// What new windows keep between them, and to the edge of the screen.
const GAP: Pixels = px(8.);

/// The screens, without the taskbar and a little at the edges.
fn screens(cx: &App) -> Vec<Bounds<Pixels>> {
    cx.displays().iter().map(|display| display.visible_bounds().inset(GAP)).collect()
}

/// Where a window of this size covers as little as possible of those that are there, and then as close to the middle as
/// it gets.
fn roomiest(screen: Bounds<Pixels>, wanted: Size<Pixels>, taken: &[Bounds<Pixels>]) -> Bounds<Pixels> {
    let wanted = size(wanted.width.min(screen.size.width), wanted.height.min(screen.size.height));
    let last = point(screen.right() - wanted.width, screen.bottom() - wanted.height);
    let middle = screen.origin + (last - screen.origin) * 0.5;
    // The best place touches an edge of something, or is in the middle.
    let mut across = vec![screen.left(), middle.x, last.x];
    let mut down = vec![screen.top(), middle.y, last.y];
    for other in taken {
        across.extend([other.left() - GAP - wanted.width, other.right() + GAP]);
        down.extend([other.top(), other.top() - GAP - wanted.height, other.bottom() + GAP]);
    }
    let mut places = Vec::new();
    for x in &across {
        for y in &down {
            let origin = point((*x).min(last.x).max(screen.left()), (*y).min(last.y).max(screen.top()));
            let place = Bounds { origin, size: wanted };
            let covered: f32 = taken
                .iter()
                .map(|other| {
                    let both = place.intersect(other).size;
                    both.width.as_f32().max(0.) * both.height.as_f32().max(0.)
                })
                .sum();
            let away = origin - middle;
            places.push((covered, away.x.as_f32().hypot(away.y.as_f32()), place));
        }
    }
    let best = places.into_iter().min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    best.map_or(Bounds { origin: middle, size: wanted }, |(_, _, place)| place)
}

/// Moves it so that all of it is on the screen that this point is on.
fn onto_screen(bounds: Bounds<Pixels>, at: Point<Pixels>, cx: &App) -> Bounds<Pixels> {
    let displays = cx.displays();
    let screen = displays.iter().map(|display| display.visible_bounds()).find(|screen| screen.contains(&at));
    let Some(screen) = screen else { return bounds };
    let size = size(bounds.size.width.min(screen.size.width), bounds.size.height.min(screen.size.height));
    let origin = point(
        bounds.origin.x.min(screen.right() - size.width).max(screen.left()),
        bounds.origin.y.min(screen.bottom() - size.height).max(screen.top()),
    );
    Bounds { origin, size }
}

/// Next to the window that somebody comes from, so that both can be seen: on its right, on its left, or else a bit
/// further down on top of it. No other window of ours should be right where it opens.
fn beside(from: Bounds<Pixels>, wanted: Size<Pixels>, cx: &App) -> Bounds<Pixels> {
    let center = from.center();
    let screen = screens(cx).into_iter().find(|screen| screen.contains(&center));
    let Some(screen) = screen else { return Bounds { origin: from.origin + point(px(32.), px(32.)), size: wanted } };
    let wanted = size(wanted.width.min(screen.size.width), wanted.height.min(screen.size.height));
    let top = from.top().min(screen.bottom() - wanted.height).max(screen.top());
    if from.right() + GAP + wanted.width <= screen.right() {
        return Bounds { origin: point(from.right() + GAP, top), size: wanted };
    }
    if from.left() - GAP - wanted.width >= screen.left() {
        return Bounds { origin: point(from.left() - GAP - wanted.width, top), size: wanted };
    }
    let origin = point(
        (from.left() + px(36.)).min(screen.right() - wanted.width).max(screen.left()),
        (from.top() + px(36.)).min(screen.bottom() - wanted.height).max(screen.top()),
    );
    Bounds { origin, size: wanted }
}

/// How large something is that people look at, the first time: it gets most of the screen, and what is behind it can still
/// be seen.
fn large_on(screen: Bounds<Pixels>) -> Size<Pixels> {
    let height = screen.size.height * 0.84;
    size((height * 1.5).min(screen.size.width * 0.84), height)
}

/// Where a new window for this goes.
fn place_for(thing: &Thing, cx: &mut App) -> WindowBounds {
    match (window_for(thing, cx), &thing.look) {
        (WindowBounds::Windowed(bounds) | WindowBounds::Maximized(bounds), Some(Look { whole_screen: true, .. })) => {
            WindowBounds::Fullscreen(bounds)
        }
        (place, _) => place,
    }
}

fn window_for(thing: &Thing, cx: &mut App) -> WindowBounds {
    let name = &thing.place_name(&thing.key);
    let used = cx.global::<Open>().used.clone();
    let taken: Vec<_> = used.iter().filter_map(|window| bounds_of(*window, cx)).collect();
    // A section has its place. What belongs to one opens next to where somebody found it.
    let is_part = thing.key.contains(':') && !thing.whole;
    let from = used.last().and_then(|window| bounds_of(*window, cx));
    let screen_of = |place: Bounds<Pixels>| screens(cx).into_iter().find(|screen| screen.contains(&place.center()));
    // What people look at has one place on each screen, wherever it comes from.
    let stands = |known: Bounds<Pixels>, from: Bounds<Pixels>| {
        thing.look.is_some() && screen_of(known).is_some_and(|screen| screen_of(from) == Some(screen))
    };
    let first = match thing.look.as_ref().and(from).and_then(screen_of) {
        Some(screen) => large_on(screen),
        None => thing.size,
    };
    let mut bounds = match (known_place(name, cx), from) {
        (Some(WindowBounds::Windowed(known)), Some(from)) if stands(known, from) => known,
        (Some(WindowBounds::Windowed(known)), Some(from)) if is_part => beside(from, known.size, cx),
        (Some(WindowBounds::Windowed(known)), _) => known,
        (Some(other), _) => return other,
        (None, Some(from)) if is_part => beside(from, first, cx),
        (None, from) => {
            let near = from.and_then(|from| screens(cx).into_iter().find(|screen| screen.contains(&from.center())));
            let screen = near.or_else(|| Some(cx.primary_display()?.visible_bounds().inset(GAP)));
            match screen {
                Some(screen) => roomiest(screen, thing.size, &taken),
                None => return usual_place(name, thing.size, cx),
            }
        }
    };
    let screen = screens(cx).into_iter().find(|screen| screen.contains(&bounds.center()));
    // Not exactly on top of another one, as long as there is room to step aside.
    while taken.iter().any(|taken| {
        let away = taken.origin - bounds.origin;
        away.x.abs() < px(20.) && away.y.abs() < px(20.)
    }) {
        let next = Bounds { origin: bounds.origin + point(px(32.), px(32.)), ..bounds };
        if screen.is_none_or(|screen| next.right() > screen.right() || next.bottom() > screen.bottom()) {
            break;
        }
        bounds = next;
    }
    WindowBounds::Windowed(bounds)
}

/// `None` for the one that is busy right now, and for those that are closed.
fn bounds_of(window: AnyWindowHandle, cx: &mut App) -> Option<Bounds<Pixels>> {
    window.update(cx, |_, window, _| window.bounds()).ok()
}

/// Remembers where this window is, now and whenever it moves.
pub fn remember_window<V: 'static>(name: SharedString, window: &mut Window, cx: &mut Context<V>) -> Subscription {
    observe_place(window, cx, move |_, place, cx| {
        cx.global_mut::<Places>().windows.insert(name.to_string(), place);
        save_soon(cx);
    })
}

/// Hears where a window is once it stays there. X11 gives a window the size of the screen a moment before it says that the
/// window fills the screen, and that size is not one to come back to.
fn observe_place<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    then: impl Fn(&mut V, Place, &mut Context<V>) + 'static,
) -> Subscription {
    let (then, settling) = (Rc::new(then), Cell::new(Task::ready(())));
    cx.observe_window_bounds(window, move |_, window, cx| {
        let then = then.clone();
        settling.set(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(place) = Place::of(window) {
                    then(this, place, cx);
                }
            });
        }));
    })
}

/// Shows something: where it is open already, or else in a new window. What somebody only looks at takes the place of what
/// they looked at before.
pub fn show(thing: Thing, cx: &mut App) {
    show_and(thing, None, cx);
}

/// The same, and then does something in the window that shows it.
pub fn show_and(thing: Thing, then: Option<Then>, cx: &mut App) {
    // Whoever asks may be in the middle of something with their own window.
    cx.defer(move |cx| {
        // Everybody who asks while it opens has their turn when it is there, in the order in which they asked.
        if let Some(waiting) = cx.global_mut::<Open>().opening.get_mut(&thing.opens_as()) {
            match &thing.look {
                Some(_) => waiting.push(Box::new(move |_, cx| show_and(thing, then, cx))),
                None => waiting.extend(then),
            }
            return;
        }
        if thing.look.is_some() {
            let Some((window, view, at)) = looked_at(&thing, cx) else { return open_new(thing, then, cx) };
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| view.look_at(at, thing, window, cx));
                window.activate_window();
                if let Some(then) = then {
                    then(window, cx);
                }
            });
            return;
        }
        if let Some((window, view, at)) = find(&thing, cx) {
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| view.turn_to(at, window, cx));
                window.activate_window();
                if let Some(then) = then {
                    then(window, cx);
                }
            });
            return;
        }
        // Whoever comes for something else does not have to see what was there before.
        let thing = if then.is_none() { as_left(thing, cx) } else { thing };
        open_new(thing, then, cx);
    });
}

fn open_new(thing: Thing, then: Option<Then>, cx: &mut App) {
    let place = place_for(&thing, cx);
    cx.global_mut::<Open>().opening.insert(thing.opens_as(), then.into_iter().collect());
    open(vec![thing], 0, place, false, cx);
}

/// The page of a section with what this person saw there last, if it is one that comes back.
fn as_left(thing: Thing, cx: &mut App) -> Thing {
    if !thing.comes_back || !Account::is_in(cx) {
        return thing;
    }
    let me = cx.global::<Account>().me.user_id;
    let left = cx.global::<Places>().left.get(&me).and_then(|left| left.get(&*thing.key)).cloned();
    left.and_then(|key| self::thing(&key, cx).filter(|left| left.key == key)).unwrap_or(thing)
}

/// Opens something in a new window, also if another one shows it already. There it stays, whatever somebody looks at next.
pub fn open_window(mut thing: Thing, cx: &mut App) {
    if let Some(look) = &mut thing.look {
        look.stays = true;
    }
    cx.defer(move |cx| {
        let place = place_for(&thing, cx);
        open(vec![thing], 0, place, false, cx);
    });
}

/// Opens something in a new tab of this window.
pub fn open_tab(thing: Thing, window: &mut Window, cx: &mut App) {
    match view_of(window.window_handle().window_id(), cx) {
        Some(view) => window.defer(cx, move |window, cx| view.update(cx, |view, cx| view.add(thing, None, window, cx))),
        None => open_window(thing, cx),
    }
}

/// The tab that a page is in. A page asks for it while it is made or drawn and keeps it, because later, such as when the
/// hub answers, another tab may be in front.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InTab {
    window: WindowId,
    tab: usize,
}

impl InTab {
    pub fn here(window: &Window, cx: &App) -> Self {
        let window = window.window_handle().window_id();
        Self { window, tab: kept::tab(window, cx) }
    }

    /// The page says what it shows now, whenever that changes: for its tab, for the taskbar, and to come back to it.
    pub fn shows(
        self,
        key: impl Into<SharedString>,
        title: impl Into<SharedString>,
        sign: impl Into<Sign>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (key, title, sign) = (key.into(), title.into(), sign.into());
        let Some(view) = view_of(self.window, cx) else { return };
        // The page may be drawn by the window at this moment.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| {
                let Some(shown) = view.tabs.iter_mut().find(|shown| shown.id == self.tab) else { return };
                if shown.key != key || shown.title != title || shown.sign != sign {
                    (shown.key, shown.title, shown.sign) = (key, title, sign);
                    if shown.made.comes_back && Account::is_in(cx) {
                        let me = cx.global::<Account>().me.user_id;
                        let left = cx.global_mut::<Places>().left.entry(me).or_default();
                        left.insert(section_of(&shown.key).to_owned(), shown.key.to_string());
                    }
                    view.tell(window, cx);
                    save_soon(cx);
                    cx.notify();
                }
            });
        });
    }

    /// Whether it is the one that people see in the window in front of all others.
    pub fn is_in_front(self, cx: &App) -> bool {
        let is_active = cx.active_window().is_some_and(|active| active.window_id() == self.window);
        // The small windows have no tabs.
        is_active
            && view_of(self.window, cx).is_none_or(|view| {
                let view = view.read(cx);
                view.tabs.get(view.active).is_some_and(|tab| tab.id == self.tab)
            })
    }

    /// Something in it isn't saved, so somebody is asked before it goes. `asks` calls what it is given if it can. `None`
    /// once that is over. Until then, nothing else takes its place either.
    pub fn asks_first(self, asks: Option<Asks>, cx: &mut App) {
        let Some(view) = view_of(self.window, cx) else { return };
        cx.defer(move |cx| {
            view.update(cx, |view, _| {
                if let Some(tab) = view.tabs.iter_mut().find(|tab| tab.id == self.tab) {
                    tab.asks = asks;
                }
            });
        });
    }

    /// Closes the tab, and the window with its last one.
    pub fn close(self, window: &mut Window, cx: &mut App) {
        let Some(view) = view_of(self.window, cx) else { return };
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| {
                if let Some(at) = view.tabs.iter().position(|tab| tab.id == self.tab) {
                    view.close(at, window, cx);
                }
            });
        });
    }
}

impl InTab {
    /// The same for whoever has no window at hand, because what the tab shows is gone.
    pub fn close_by_itself(self, cx: &mut App) {
        let windows = &cx.global::<Open>().windows;
        let Some((window, _)) = windows.iter().find(|(window, _)| window.window_id() == self.window) else { return };
        let window = *window;
        cx.defer(move |cx| drop(window.update(cx, |_, window, cx| self.close(window, cx))));
    }
}

/// Closes what this window shows, and the window with its last tab.
pub fn close_tab(window: &mut Window, cx: &mut App) {
    match view_of(window.window_handle().window_id(), cx) {
        Some(view) => window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.close(view.active, window, cx));
        }),
        None => window.remove_window(),
    }
}

/// Closes a window with everything in it. Whoever wrote something there that isn't saved is asked first.
pub fn close_window(window: &mut Window, cx: &mut App) {
    if can_close(window, cx) {
        window.remove_window();
    }
}

/// Whether nothing in a window has to be asked about. Otherwise it is asked, and the window goes when it can.
fn can_close(window: &mut Window, cx: &mut App) -> bool {
    let Some(view) = view_of(window.window_handle().window_id(), cx) else { return true };
    let Some(at) = view.read(cx).tabs.iter().position(|tab| tab.asks.is_some()) else { return true };
    window.defer(cx, move |window, cx| view.update(cx, |view, cx| view.ask(at, close_window, window, cx)));
    false
}

/// Goes to the next tab, or the one before.
pub fn next_tab(forward: bool, window: &mut Window, cx: &mut App) {
    if let Some(view) = view_of(window.window_handle().window_id(), cx) {
        view.update(cx, |view, cx| {
            let count = view.tabs.len();
            let next = if forward { view.active + 1 } else { view.active + count - 1 } % count;
            view.turn_to(next, window, cx);
        });
    }
}

/// One more tab with the same section.
pub fn new_tab(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(key) = view_of(id, cx).map(|view| view.read(cx).shown().key.clone()) else { return };
    let section = key.split(':').next().unwrap_or_default().to_owned();
    if let Some(thing) = thing(&section, cx) {
        open_tab(thing, window, cx);
    }
}

/// Opens what this window shows once more, in a window next to it.
pub fn show_twice(window: &mut Window, cx: &mut App) {
    let Some(key) = shown_in(window.window_handle().window_id(), cx) else { return };
    let here = window.bounds();
    cx.defer(move |cx| {
        let Some(thing) = thing(&key, cx) else { return };
        let place = WindowBounds::Windowed(beside(here, here.size, cx));
        open(vec![thing], 0, place, false, cx);
    });
}

/// Gives the tab in front a window of its own.
pub fn tab_to_window(window: &mut Window, cx: &mut App) {
    if let Some(view) = view_of(window.window_handle().window_id(), cx) {
        let at = view.read(cx).active;
        window.defer(cx, move |window, cx| view.update(cx, |view, cx| view.pull_out(at, None, window, cx)));
    }
}

/// Brings the things in all windows together as tabs of this one.
pub fn gather(window: &mut Window, cx: &mut App) {
    let here = window.window_handle().window_id();
    let Some(view) = view_of(here, cx) else { return };
    let can_come = |view: &Entity<HubWindow>| view.read(cx).tabs.iter().all(|tab| tab.asks.is_none());
    let others = cx.global::<Open>().windows.iter();
    let others: Vec<_> = others.filter(|(other, view)| other.window_id() != here && can_come(view)).cloned().collect();
    window.defer(cx, move |window, cx| {
        for (other, from) in others {
            let things: Vec<_> = from.update(cx, |from, cx| from.tabs.iter().filter_map(|tab| tab.again(cx)).collect());
            view.update(cx, |view, cx| {
                for thing in things {
                    view.add(thing, None, window, cx);
                }
            });
            // It goes on here, so there is nothing to bring back.
            cx.global_mut::<Open>().windows.retain(|(window, _)| *window != other);
            let _ = other.update(cx, |_, window, _| window.remove_window());
        }
    });
}

/// Brings back the tab or window that was closed last.
pub fn bring_back(cx: &mut App) {
    if let Some(saved) = cx.global_mut::<Open>().closed.pop() {
        cx.defer(move |cx| open_saved(&saved, cx));
    }
}

/// Whether there is a tab or window to bring back.
pub fn can_bring_back(cx: &App) -> bool {
    !cx.global::<Open>().closed.is_empty()
}

/// Keeps this window above all others, or lets it go again.
pub fn stay_on_top(window: &mut Window, cx: &mut App) {
    if let Some(view) = view_of(window.window_handle().window_id(), cx) {
        view.update(cx, |view, cx| {
            view.on_top = !view.on_top;
            keep_on_top(view.on_top, window);
            save_soon(cx);
            cx.notify();
        });
    }
}

pub fn is_on_top(window: WindowId, cx: &App) -> bool {
    view_of(window, cx).is_some_and(|view| view.read(cx).on_top)
}

/// Opens a window. `at` is where it goes.
fn open(things: Vec<Thing>, active: usize, at: WindowBounds, on_top: bool, cx: &mut App) {
    let Some(opening) = Opening::new(things, active, at, on_top, cx) else { return };
    cx.spawn(async move |cx| _ = opening.show(cx).await).detach();
}

/// X11 only lets a window fill the screen once people can see it, and forgets that it was asked before.
fn fill_screen(at: WindowBounds, window: &mut Window) {
    match at {
        WindowBounds::Fullscreen(_) if !window.is_fullscreen() => window.toggle_fullscreen(),
        WindowBounds::Maximized(_) if !window.is_maximized() => window.zoom_window(),
        _ => {}
    }
}

/// A window on its way. It is there, but nobody sees it.
struct Opening {
    first: Thing,
    at: WindowBounds,
    window: Task<Option<AnyWindowHandle>>,
    arrival: Arrival,
}

impl Opening {
    fn new(things: Vec<Thing>, active: usize, at: WindowBounds, on_top: bool, cx: &mut App) -> Option<Self> {
        let first = things.get(active).or(things.first())?.clone();
        let hides_list = cx.global::<Places>().without_list.contains(&first.place_name(&first.key));
        let options = app_window_options(first.title.clone(), app_id(), at, first.least);
        // It shows itself once it has everything, so nobody sees it empty.
        let (options, arrival) = (WindowOptions { show: false, ..options }, Arrival::new(cx));
        hub_ui::mark("a window is asked for");
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            hub_ui::mark("the window is there");
            let view = cx.new(|cx| HubWindow::new(on_top, window, cx));
            let handle = window.window_handle();
            // Pages ask for it while they are made.
            cx.global_mut::<Open>().windows.push((handle, view.clone()));
            if hides_list {
                hub_ui::start_without_list(window, cx);
            }
            view.update(cx, |view, cx| {
                for thing in things {
                    view.add(thing, None, window, cx);
                }
                view.turn_to(active.min(view.tabs.len() - 1), window, cx);
            });
            hub_ui::mark("its page is made");
            view
        });
        let window = cx.spawn(async move |_| match opening.await {
            Ok((window, _)) => Some(window),
            Err(error) => {
                tracing::error!(%error, "a window could not be opened");
                None
            }
        });
        Some(Self { first, at, window, arrival })
    }

    /// One that somebody had open before.
    fn saved(saved: &Saved, cx: &mut App) -> Option<Self> {
        // What has become a part of something else by now is there already, wherever that is open.
        let make = |(at, key): (usize, &String)| {
            let thing = thing(key, cx).filter(|thing| thing.key == *key)?;
            Some(if saved.whole.contains(&at) { thing.whole() } else { thing })
        };
        let things: Vec<_> = saved.tabs.iter().enumerate().filter_map(make).collect();
        let first = things.first()?;
        let place = saved.place.and_then(|place| place.bounds(cx)).unwrap_or_else(|| place_for(first, cx));
        Self::new(things, saved.active, place, saved.on_top, cx)
    }

    /// Gives back its window, which may take a moment longer until it is in front.
    async fn show(self, cx: &mut gpui_kit::AsyncApp) -> Option<AnyWindowHandle> {
        let Self { first, at, window, arrival } = self;
        let opened = window.await;
        hub_ui::mark("the page is drawn, and waits for what it shows");
        arrival.complete(cx).await;
        hub_ui::mark("the window has everything");
        cx.update(|cx| {
            let then = cx.global_mut::<Open>().opening.remove(&first.opens_as()).unwrap_or_default();
            if let Some(window) = opened {
                let _ = window.update(cx, |_, window, cx| {
                    window.activate_window();
                    if cfg!(target_os = "linux") {
                        fill_screen(at, window);
                    }
                    for then in then {
                        then(window, cx);
                    }
                });
            }
            save_soon(cx);
        });
        opened
    }
}

fn open_saved(saved: &Saved, cx: &mut App) {
    if let Some(opening) = Opening::saved(saved, cx) {
        cx.spawn(async move |cx| _ = opening.show(cx).await).detach();
    }
}

/// Opens many of them with a breath after each, so that whatever is on the screen goes on moving. The last one is in
/// front.
fn open_all(windows: Vec<Saved>, cx: &mut App) {
    const BREATH: Duration = Duration::from_millis(8);
    /// The system may not let it come to the front at all.
    const LONGEST: Duration = Duration::from_millis(400);

    if windows.is_empty() {
        return;
    }
    let who = cx.global::<Account>().me.user_id;
    let windows: Vec<_> = windows.into_iter().map(Rc::new).collect();
    let open = cx.global_mut::<Open>();
    open.returning += 1;
    open.coming.extend(windows.iter().cloned());
    cx.spawn(async move |cx| {
        let has_come = |saved: &Rc<Saved>, cx: &mut App| {
            cx.global_mut::<Open>().coming.retain(|other| !Rc::ptr_eq(other, saved));
        };
        let mut all = Vec::new();
        for saved in windows {
            let is_still_there = |cx: &App| Account::is_in(cx) && cx.global::<Account>().me.user_id == who;
            match cx.update(|cx| is_still_there(cx).then(|| Opening::saved(&saved, cx)).flatten()) {
                Some(opening) => all.push((opening, saved)),
                None => cx.update(|cx| has_come(&saved, cx)),
            }
            cx.background_executor().timer(BREATH).await;
        }
        for (opening, saved) in all {
            let (window, asked) = (opening.show(cx).await, Instant::now());
            cx.update(|cx| has_come(&saved, cx));
            let comes = |window: AnyWindowHandle, cx: &mut App| {
                window.update(cx, |_, window, _| !window.is_window_active()).unwrap_or(false)
            };
            cx.background_executor().timer(BREATH).await;
            while asked.elapsed() < LONGEST && window.is_some_and(|window| cx.update(|cx| comes(window, cx))) {
                cx.background_executor().timer(BREATH).await;
            }
        }
        cx.update(|cx| cx.global_mut::<Open>().returning -= 1);
    })
    .detach();
}

fn view_of(window: WindowId, cx: &App) -> Option<Entity<HubWindow>> {
    let windows = &cx.try_global::<Open>()?.windows;
    windows.iter().find(|(handle, _)| handle.window_id() == window).map(|(_, view)| view.clone())
}

/// The window where somebody looks at this already, or where it goes: the one with what they looked at last in this section,
/// unless that is to stay.
fn looked_at(thing: &Thing, cx: &App) -> Option<(AnyWindowHandle, Entity<HubWindow>, usize)> {
    let look = thing.look.as_ref()?;
    let windows = by_last_use(cx);
    let place = |is_it: &dyn Fn(&Tab, &Look) -> bool, only_active: bool| {
        windows.iter().find_map(|(window, view)| {
            let shown = view.read(cx);
            let at = shown.tabs.iter().enumerate().position(|(at, tab)| {
                (!only_active || at == shown.active) && tab.made.look.as_ref().is_some_and(|look| is_it(tab, look))
            })?;
            Some((*window, view.clone(), at))
        })
    };
    let is_same = |tab: &Tab, its: &Look| tab.key == thing.key && look.is_done_by(its);
    let gives_way =
        |tab: &Tab, its: &Look| !its.stays && tab.asks.is_none() && section_of(&tab.key) == section_of(&thing.key);
    place(&is_same, false).or_else(|| place(&gives_way, true))
}

/// All windows with things in them, the one that was used last first.
fn by_last_use(cx: &App) -> Vec<(AnyWindowHandle, Entity<HubWindow>)> {
    let open = cx.global::<Open>();
    let mut windows = open.windows.clone();
    windows.sort_by_key(|(window, _)| std::cmp::Reverse(open.used.iter().position(|used| used == window)));
    windows
}

/// Where something is open. A section counts as open wherever its page is, whatever that shows.
fn find(thing: &Thing, cx: &App) -> Option<(AnyWindowHandle, Entity<HubWindow>, usize)> {
    let is_it = |tab: &Tab| {
        tab.key == thing.key
            || (thing.whole && tab.made.whole && !thing.key.contains(':') && section_of(&tab.key) == &*thing.key)
    };
    by_last_use(cx).into_iter().find_map(|(window, view)| {
        let shown = view.read(cx);
        let at = if is_it(shown.tabs.get(shown.active)?) { shown.active } else { shown.tabs.iter().position(is_it)? };
        Some((window, view.clone(), at))
    })
}

pub(crate) fn section_of(key: &str) -> &str {
    key.split(':').next().unwrap_or_default()
}

/// The window that shows this, if there is one.
pub fn own_window(key: &str, cx: &App) -> Option<AnyWindowHandle> {
    let open = cx.try_global::<Open>()?;
    let shows = |window: &AnyWindowHandle| {
        open.shows.get(&window.window_id()).is_some_and(|shows| shows.keys.iter().any(|shown| shown == key))
    };
    open.windows.iter().map(|(window, _)| *window).find(shows)
}

/// Whether something is opening right now. It has been asked for, but nobody can see it yet.
pub fn is_opening(cx: &App) -> bool {
    let open = cx.global::<Open>();
    open.returning > 0 || !open.opening.is_empty()
}

/// Whether a window shows this, or anything of a section if it is one.
pub fn own_section(key: &str, cx: &App) -> bool {
    let shows = cx.global::<Open>().shows.values().flat_map(|shows| &shows.keys);
    shows.into_iter().any(|shown| shown == key || (!key.contains(':') && section_of(shown) == key))
}

/// Notes that somebody does something in this window.
pub(crate) fn note_use(window: &Window, cx: &mut App) {
    let here = Some(window.window_handle().window_id());
    if cx.global::<Open>().here != here {
        cx.global_mut::<Open>().here = here;
    }
}

/// Where somebody did something last, without the small windows that come and go.
pub(crate) fn last_window(cx: &App) -> Option<WindowId> {
    let open = cx.global::<Open>();
    open.here.or_else(|| open.used.last().map(|window| window.window_id()))
}

/// Calls `then` when windows open or close, or show something else.
pub fn on_windows_change<V: 'static>(
    cx: &mut Context<V>,
    then: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global::<Shown>(then)
}

/// Set when somebody closes the last window.
struct NoneLeft;

impl Global for NoneLeft {}

/// Calls this whenever somebody closes the last window. What comes up by itself, such as a call, does not count.
pub fn when_none_is_left(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<NoneLeft>(then).detach();
}

/// The window that somebody used last, if there is any. Not one that came up by itself.
pub fn window_used_last(cx: &App) -> Option<AnyWindowHandle> {
    cx.global::<Open>().used.last().copied()
}

/// Whether this is Home or the start window, the only ones that stay and have no tabs.
pub fn is_home(window: WindowId, cx: &App) -> bool {
    let open = cx.global::<Open>();
    open.used.iter().any(|used| used.window_id() == window) && !open.shows.contains_key(&window)
}

/// Whether somebody looks at this section right now, or at Home, which has what is new in all of them.
pub fn is_looked_at(section: &str, cx: &App) -> bool {
    let Some(window) = cx.active_window().map(|window| window.window_id()) else { return false };
    is_home(window, cx) || shown_in(window, cx).is_some_and(|key| section_of(&key) == section)
}

/// Whether Home is open. On most computers it never is, because there the same things are on the desktop.
pub(crate) fn has_home_window(cx: &App) -> bool {
    let open = cx.global::<Open>();
    open.used.iter().map(|window| window.window_id()).any(|window| is_home(window, cx) && open.start != Some(window))
}

/// The same for something that is not a view.
pub(crate) fn when_shown(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<Shown>(then).detach();
}

/// All windows that stay, with what each one shows. Home shows nothing of that kind.
pub(crate) fn windows_and_what_they_show(cx: &App) -> Vec<(AnyWindowHandle, Option<Seen>)> {
    let open = cx.global::<Open>();
    let seen = |window: &AnyWindowHandle| {
        let shows = open.shows.get(&window.window_id())?;
        Some(Seen { key: shows.keys.get(shows.active)?.clone(), whole: shows.whole })
    };
    open.used.iter().map(|window| (*window, seen(window))).collect()
}

/// Brings a window to the front.
pub fn show_window(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.activate_window())));
}

/// What a window shows right now, by its key.
pub fn shown_in(window: WindowId, cx: &App) -> Option<SharedString> {
    let shows = cx.try_global::<Open>()?.shows.get(&window)?;
    shows.keys.get(shows.active).cloned()
}

pub fn tab_count(window: WindowId, cx: &App) -> usize {
    cx.global::<Open>().shows.get(&window).map_or(0, |shows| shows.keys.len())
}

/// How many windows there are.
pub fn window_count(cx: &App) -> usize {
    cx.global::<Open>().windows.len()
}

/// Closes all of them, because whoever they are for has left. They come back when that person does.
pub fn close_own_windows(cx: &mut App) {
    save(cx);
    cx.global_mut::<Places>().waiting = None;
    let open = cx.global_mut::<Open>();
    open.closed.clear();
    open.coming.clear();
    let windows: Vec<_> = open.windows.drain(..).map(|(window, _)| window).collect();
    for window in windows {
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
    }
}

/// Somebody is in, but has opened nothing yet, or only one page. What they had open comes back when they open Home.
pub fn keep_windows_for_later(cx: &mut App) {
    let me = cx.global::<Account>().me.user_id;
    let places = cx.global_mut::<Places>();
    places.waiting = Some(places.open.get(&me).cloned().unwrap_or_default());
}

/// Opens what this person had open when they left or closed the app. False if that was nothing.
pub fn reopen_windows(cx: &mut App) -> bool {
    let me = cx.global::<Account>().me.user_id;
    let places = cx.global_mut::<Places>();
    let known = places.waiting.take().or_else(|| places.open.remove(&me));
    let is_there = |saved: &Saved| saved.tabs.iter().all(|key| own_window(key, cx).is_some());
    let windows: Vec<_> = known.unwrap_or_default().into_iter().filter(|saved| !is_there(saved)).collect();
    let is_any = !windows.is_empty();
    open_all(windows, cx);
    is_any
}

/// The names of the sets of windows that this person has.
pub fn window_sets(cx: &App) -> Vec<SharedString> {
    let me = cx.global::<Account>().me.user_id;
    let sets = cx.global::<Places>().sets.get(&me);
    sets.into_iter().flatten().map(|set| set.name.clone().into()).collect()
}

/// Remembers the windows that are open now under a name.
pub fn save_window_set(name: &str, cx: &mut App) {
    let windows = saved_windows(cx);
    let me = cx.global::<Account>().me.user_id;
    let sets = cx.global_mut::<Places>().sets.entry(me).or_default();
    let set = Set { name: name.to_owned(), windows };
    match sets.iter_mut().find(|known| known.name == name) {
        Some(known) => *known = set,
        None => sets.push(set),
    }
    save(cx);
    cx.draw_changed();
}

pub fn forget_window_set(name: &str, cx: &mut App) {
    let me = cx.global::<Account>().me.user_id;
    cx.global_mut::<Places>().sets.entry(me).or_default().retain(|set| set.name != name);
    save(cx);
    cx.draw_changed();
}

/// Opens the windows of a set where they were. Others stay as they are, and those with the same in them give way.
pub fn open_window_set(name: &str, cx: &mut App) {
    let me = cx.global::<Account>().me.user_id;
    let sets = cx.global::<Places>().sets.get(&me);
    let Some(set) = sets.and_then(|sets| sets.iter().find(|set| set.name == name)).cloned() else { return };
    // The page of a section is the same one, whatever it shows at the moment.
    let same_as = |key: &str, whole: bool| if whole { section_of(key).to_owned() } else { key.to_owned() };
    let sets: Vec<Vec<String>> = set
        .windows
        .iter()
        .map(|saved| {
            let mut is_whole =
                |at, key: &str| saved.whole.contains(&at) || thing(key, cx).is_some_and(|thing| thing.whole);
            saved.tabs.iter().enumerate().map(|(at, key)| same_as(key, is_whole(at, key))).collect()
        })
        .collect();
    let same: Vec<_> = cx
        .global::<Open>()
        .windows
        .iter()
        .filter(|(_, view)| {
            let tabs = &view.read(cx).tabs;
            sets.iter().any(|saved| tabs.iter().all(|tab| saved.contains(&same_as(&tab.key, tab.made.whole))))
        })
        .map(|(window, _)| *window)
        .collect();
    cx.defer(move |cx| {
        for window in same {
            let _ = window.update(cx, |_, window, cx| close_window(window, cx));
        }
        open_all(set.windows, cx);
    });
}

fn saved_windows(cx: &App) -> Vec<Saved> {
    let open = cx.global::<Open>();
    // The one in front comes last, so that it is in front again when they open one after the other.
    let mut windows: Vec<_> = open.windows.iter().collect();
    windows.sort_by_key(|(window, _)| open.used.iter().position(|used| used == window));
    windows.into_iter().map(|(_, view)| view.read(cx).saved()).collect()
}

fn still_coming(cx: &App) -> Vec<Saved> {
    let is_there = |saved: &Saved| saved.tabs.iter().all(|key| own_window(key, cx).is_some());
    let coming = cx.global::<Open>().coming.iter();
    coming.filter(|saved| !is_there(saved)).map(|saved| Saved::clone(saved)).collect()
}

fn save_soon(cx: &mut App) {
    let saving = cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(500)).await;
        cx.update(save);
    });
    cx.global_mut::<Places>().saving = Some(saving);
}

fn save(cx: &mut App) {
    // Whoever is not signed in has nothing open. That is not what they left.
    if !Account::is_in(cx) {
        return;
    }
    let me = cx.global::<Account>().me.user_id;
    let mut open = saved_windows(cx);
    // They come from the back to the front.
    open.extend(still_coming(cx));
    let has_start = cx.global::<Open>().start.is_some();
    let sides = hub_ui::side_widths(cx);
    let places = cx.global_mut::<Places>();
    // As long as nothing is open, what they had before counts.
    if places.waiting.is_none() || !open.is_empty() {
        places.open.insert(me, open);
    }
    if has_start {
        places.with_start.insert(me);
    } else {
        places.with_start.remove(&me);
    }
    places.sides.extend(sides);
    write(places);
}

fn write(places: &Places) {
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec_pretty(places)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the places of the windows could not be saved");
    }
}

/// Writes down where everything is, before the app closes.
pub fn save_windows(cx: &mut App) {
    save(cx);
}

/// Forgets what somebody had open. They must not be signed in.
pub(crate) fn forget_account(account: Uuid, cx: &mut App) {
    let places = cx.global_mut::<Places>();
    places.open.remove(&account);
    places.with_start.remove(&account);
    places.left.remove(&account);
    places.sets.remove(&account);
    write(places);
}

fn file() -> Option<PathBuf> {
    Some(crate::folder()?.join("windows.json"))
}

struct Tab {
    /// Tells tabs apart that show the same.
    id: usize,
    key: SharedString,
    title: SharedString,
    sign: Sign,
    /// What it was made from. It shows something else by now if the key is another one.
    made: Thing,
    view: AnyView,
    /// Where somebody was typing in it.
    focus: Option<FocusHandle>,
    /// See [`InTab::asks_first`].
    asks: Option<Asks>,
}

/// A window with things in it. With more than one there is a row of tabs.
struct HubWindow {
    tabs: Vec<Tab>,
    active: usize,
    next: usize,
    on_top: bool,
    /// How far the row of tabs is scrolled, when there are more than fit.
    scroll: ScrollHandle,
    place: Option<Place>,
    /// What the taskbar shows for it: the picture, what it belongs to, and how large everything is on this screen.
    signed: Option<(Sign, SharedString, f32, IconLook)>,
    _follows: Follows,
    _others: [Subscription; 6],
}

/// How wide a tab is if there is no room for more.
const TAB_LEAST: Pixels = px(38.);

/// A tab under the pointer of somebody.
struct DraggedTab {
    sign: Sign,
    title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        // The window cannot draw beside itself, and a label that sticks to its edge says nothing.
        if is_outside(window.mouse_position(), window) {
            return div();
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(32.))
            .max_w(px(220.))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .on_glass(glass(style.metrics.control_radius).high(1.6))
            .font_family(style.text_font.clone())
            .text_body(&style)
            .child(self.sign.small())
            .child(div().truncate().child(self.title.clone()))
    }
}

impl Tab {
    /// Makes it again, for another window. What isn't saved would be lost on the way.
    fn again(&self, cx: &mut App) -> Option<Thing> {
        if self.asks.is_some() {
            return None;
        }
        if self.key == self.made.key { Some(self.made.clone()) } else { thing(&self.key, cx) }
    }
}

impl HubWindow {
    fn new(on_top: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        show_window_menu(window, cx);
        if on_top {
            keep_on_top(true, window);
        }
        before_closing(window, cx, can_close);
        let moved = observe_place(window, cx, |this: &mut Self, place, cx| {
            this.place = Some(place);
            let name = this.shown().made.place_name(&this.shown().key);
            cx.global_mut::<Places>().windows.insert(name, place);
            save_soon(cx);
        });
        // Another screen may want it in another size.
        let signs = cx.observe_window_bounds(window, |this, window, cx| this.show_sign(window, cx));
        let lists = hub_ui::observe_lists(window, cx, |this, window, cx| {
            let Some(shown) = this.tabs.get(this.active) else { return };
            let name = shown.made.place_name(&shown.key);
            let hides = hub_ui::hides_list(window, cx);
            let known = &mut cx.global_mut::<Places>().without_list;
            if hides != known.contains(&name) && window.is_window_active() {
                if hides {
                    known.insert(name)
                } else {
                    known.remove(&name)
                };
                save_soon(cx);
            }
        });
        let faces = cx.observe_global_in::<Faces>(window, |this, window, cx| {
            this.signed = None;
            this.show_sign(window, cx);
        });
        Self {
            tabs: Vec::new(),
            active: 0,
            next: 0,
            on_top,
            scroll: ScrollHandle::new(),
            place: Place::of(window),
            signed: None,
            _follows: Style::follow_system(window, cx),
            _others: [
                faces,
                lists,
                moved,
                signs,
                cx.observe_global::<HubIs>(|_, cx| cx.notify()),
                follow_window(window, cx),
            ],
        }
    }

    fn shown(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn saved(&self) -> Saved {
        let tabs = self.tabs.iter().map(|tab| tab.key.to_string()).collect();
        let whole = (0..self.tabs.len()).filter(|at| self.tabs[*at].made.whole).collect();
        Saved { tabs, active: self.active, place: self.place, on_top: self.on_top, whole }
    }

    /// Has the page draw the tabs as they are now. As on a Mac, a single one isn't shown.
    fn show_tabs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let draw = move |window: &mut Window, cx: &mut App| {
            let Some(this) = this.upgrade() else { return Empty.into_any_element() };
            this.draw(cx, |this, cx| this.row(window, cx).into_any_element())
        };
        set_tabs(self.tabs.len() > 1, draw, window, cx);
    }

    /// Tells everybody else what it shows: the pages, which ask how much room they have, and the taskbar.
    fn tell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tabs(window, cx);
        let Tab { made, view, .. } = self.shown();
        set_rail(made.rail, window, cx);
        set_arranged(made.how_arranged.and_then(|how| how(view, cx)), window, cx);
        let keys = self.tabs.iter().map(|tab| tab.key.clone()).collect();
        let Tab { made, key, .. } = self.shown();
        let shows = Shows { keys, active: self.active, whole: made.whole || !key.contains(':') };
        cx.global_mut::<Open>().shows.insert(window.window_handle().window_id(), shows);
        cx.set_global(Shown);
        // As programs do it: what is open, and then in what.
        let Tab { key, title, .. } = self.shown();
        let title = match thing(section_of(key), cx).filter(|whole| whole.title != *title) {
            // What it is called may not be known yet.
            Some(whole) if title.is_empty() => whole.title.to_string(),
            Some(whole) => format!("{title} - {}", whole.title),
            None => title.to_string(),
        };
        set_title(&title, window);
        self.show_sign(window, cx);
    }

    /// The taskbar shows each part of the app like a program of its own, and each window with what is in it.
    fn show_sign(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Tab { key, sign, .. } = self.shown();
        // Screens that the AI made have nothing in common but that.
        let (whole, of_whole) = match thing(section_of(key), cx) {
            Some(whole) => (whole.key, Some(whole.sign)),
            None => (key.clone(), None),
        };
        let now = (sign.clone(), whole, window.scale_factor(), cx.style().app_icons);
        // Who somebody writes with tells windows apart, here and where the system lists them beside those of other programs.
        // The icon of a place would hide what part of the app it is.
        let shown = match (&now.0, of_whole) {
            (Sign::Icon(_), Some(whole @ Sign::Icon(_))) => whole,
            (sign, _) => sign.clone(),
        };
        set_corner(shown.clone(), window, cx);
        if self.signed.as_ref() == Some(&now) {
            return;
        }
        match &shown {
            Sign::Icon(icon) => set_window_icon(*icon, window, cx),
            Sign::Face { name, person } => {
                set_window_face(name, *person, window, cx);
            }
            Sign::Emoji { emoji, .. } => set_window_emoji(emoji, window, cx),
            Sign::Photo { name, of } => set_window_face(name, Some(*of), window, cx),
            // The system shows it too small for two faces.
            Sign::Two { .. } => set_window_icon(Icon::Named("group"), window, cx),
        }
        taskbar::follow_style(cx);
        if self.signed.as_ref().is_none_or(|before| before.1 != now.1) {
            taskbar::join(&now.1, window, cx);
        }
        self.signed = Some(now);
    }

    /// Puts something in a new tab at a place, or after the one in front, and goes there.
    fn add(&mut self, thing: Thing, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next;
        self.next += 1;
        let handle = window.window_handle().window_id();
        kept::set_tab(handle, id, cx);
        let at = at.unwrap_or(self.active + 1).min(self.tabs.len());
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.focus = window.focused(cx);
        }
        // The page may say what it shows while it is made, so its place has to be there. It cannot ask this window for
        // anything then.
        let view = (thing.make)(window, cx);
        let (key, title, sign) = (thing.key.clone(), thing.title.clone(), thing.sign.clone());
        self.tabs.insert(at, Tab { id, key, title, sign, made: thing, view, focus: None, asks: None });
        self.active = at;
        self.scroll.scroll_to_item(at);
        self.tell(window, cx);
        save_soon(cx);
        cx.notify();
    }

    fn turn_to(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at != self.active {
            let focus = window.focused(cx);
            self.shown_mut().focus = focus;
            self.active = at;
            if let Some(focus) = self.shown_mut().focus.take() {
                window.focus(&focus, cx);
            }
        }
        kept::set_tab(window.window_handle().window_id(), self.shown().id, cx);
        self.scroll.scroll_to_item(self.active);
        self.tell(window, cx);
        cx.notify();
    }

    /// Shows the next thing that somebody looks at in this tab, unless it does so already.
    fn look_at(&mut self, at: usize, thing: Thing, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(at, window, cx);
        let (Some(look), Some(its)) = (&thing.look, &self.tabs[at].made.look) else { return };
        if self.tabs[at].key == thing.key && look.is_done_by(its) {
            return;
        }
        let whole_screen = look.whole_screen;
        self.add(thing, Some(at + 1), window, cx);
        // As if it had always been there. Nobody looks for what they saw before among what they closed.
        let gone = self.tabs.remove(at);
        kept::tab_closed(window.window_handle().window_id(), gone.id, cx);
        self.active = at;
        self.tell(window, cx);
        if whole_screen && !window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    /// Asks about what isn't saved in a tab, and goes on once that is settled.
    fn ask(
        &mut self,
        at: usize,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.turn_to(at, window, cx);
        let Tab { id, asks: Some(asks), .. } = &self.tabs[at] else { return };
        let (id, asks, this) = (*id, asks.clone(), cx.weak_entity());
        let settled = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, _| {
                if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.asks = None;
                }
            });
            then(window, cx);
        };
        window.defer(cx, move |window, cx| asks(Box::new(settled), window, cx));
    }

    fn shown_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Takes a tab away. The window goes with the last one.
    fn remove(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        let gone = self.tabs.remove(at);
        kept::tab_closed(id, gone.id, cx);
        if at < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
        let active = self.active;
        self.turn_to(active, window, cx);
        if let Some(focus) = self.shown_mut().focus.take() {
            window.focus(&focus, cx);
        }
        save_soon(cx);
    }

    fn close(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[at].asks.is_some() {
            let tab = InTab { window: window.window_handle().window_id(), tab: self.tabs[at].id };
            return self.ask(at, move |window, cx| tab.close(window, cx), window, cx);
        }
        if self.tabs.len() == 1 {
            window.remove_window();
            return;
        }
        let Tab { key, made, .. } = &self.tabs[at];
        let whole = if made.whole { vec![0] } else { Vec::new() };
        was_closed(Saved { tabs: vec![key.to_string()], active: 0, place: None, on_top: false, whole }, cx);
        self.remove(at, window, cx);
    }

    /// Gives a tab a window of its own. `at` is where somebody let go of it, on the screen.
    fn pull_out(&mut self, tab: usize, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 {
            return;
        }
        let Some(thing) = self.tabs[tab].again(cx) else { return };
        let here = window.bounds();
        let place = match at {
            Some(at) => onto_screen(Bounds { origin: at - point(px(110.), px(18.)), size: here.size }, at, cx),
            None => beside(here, here.size, cx),
        };
        self.remove(tab, window, cx);
        cx.defer(move |cx| open(vec![thing], 0, WindowBounds::Windowed(place), false, cx));
    }

    /// Somebody lets go of a tab over the place of another one, or over the end of the row.
    fn dropped(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, id)) = cx.global_mut::<Open>().dragged.take() else { return };
        if from == window.window_handle().window_id() {
            let Some(was) = self.tabs.iter().position(|tab| tab.id == id) else { return };
            let active = self.shown().id;
            let tab = self.tabs.remove(was);
            self.tabs.insert(at.min(self.tabs.len()), tab);
            self.active = self.tabs.iter().position(|tab| tab.id == active).unwrap_or_default();
            self.show_tabs(window, cx);
            save_soon(cx);
            return;
        }
        let other = cx.global::<Open>().windows.iter().find(|(window, _)| window.window_id() == from).cloned();
        let Some((other, view)) = other else { return };
        let here = window.window_handle();
        // Both windows have to be free for this.
        cx.defer(move |cx| {
            let thing = view.update(cx, |view, cx| view.tabs.iter().find(|tab| tab.id == id)?.again(cx));
            let Some(thing) = thing else { return };
            let _ = other.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| match view.tabs.iter().position(|tab| tab.id == id) {
                    Some(_) if view.tabs.len() == 1 => {
                        // It goes on in the other window, so there is nothing to bring back.
                        cx.global_mut::<Open>().windows.retain(|(window, _)| *window != other);
                        window.remove_window();
                    }
                    Some(at) => view.remove(at, window, cx),
                    None => {}
                });
            });
            let _ = here.update(cx, |_, window, cx| {
                if let Some(view) = view_of(window.window_handle().window_id(), cx) {
                    view.update(cx, |view, cx| view.add(thing, Some(at), window, cx));
                }
                window.activate_window();
            });
        });
    }

    fn tab_menu(&self, at: usize, place: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let alone = self.tabs.len() == 1;
        let mut options = vec![(Picked::from("Duplicate").icon(Icon::Add), 0)];
        if !alone {
            options.push((Picked::from("Move to a new window").icon(Icon::Apart), 1));
        }
        options.push((Picked::from("Close").icon(Icon::Close).divided(), 2));
        if !alone {
            options.push((Picked::from("Close other tabs"), 3));
        }
        let (options, deeds): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let view = cx.entity();
        let key = self.tabs[at].key.clone();
        let id = self.tabs[at].id;
        open_menu(
            place,
            options,
            move |index, window, cx| {
                let deed = deeds[index];
                let again = if deed == 0 { thing(&key, cx) } else { None };
                view.update(cx, |view, cx| {
                    let Some(at) = view.tabs.iter().position(|tab| tab.id == id) else { return };
                    match deed {
                        0 => {
                            if let Some(again) = again {
                                view.add(again, Some(at + 1), window, cx);
                            }
                        }
                        1 => view.pull_out(at, None, window, cx),
                        2 => view.close(at, window, cx),
                        _ => {
                            view.turn_to(at, window, cx);
                            let goes = |tab: &Tab| tab.id != id && tab.asks.is_none();
                            while let Some(other) = view.tabs.iter().position(goes) {
                                view.close(other, window, cx);
                            }
                            // One question at a time.
                            if let Some(other) = view.tabs.iter().position(|tab| tab.id != id) {
                                view.close(other, window, cx);
                            }
                        }
                    }
                });
            },
            window,
            cx,
        );
    }

    /// `room` is about how wide each of them can be.
    fn tab(&self, at: usize, tab: &Tab, room: Pixels, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = style.colors.clone();
        let is_active = at == self.active;
        // The tab in front can always be closed. The others need the room for their names first.
        let (has_button, has_name) = match is_active {
            true => (true, room >= px(100.)),
            false => (room >= px(110.), room >= px(60.)),
        };
        let least = if is_active { px(74.) } else { TAB_LEAST };
        let id = tab.id;
        let (sign, title) = (tab.sign.clone(), tab.title.clone());
        let group = SharedString::from(format!("tab-{id}"));
        div()
            .id(("tab", id))
            .group(group.clone())
            .role(Role::Tab)
            .aria_label(tab.title.clone())
            .aria_selected(is_active)
            // The wheel is for the row.
            .block_mouse_except_scroll()
            .relative()
            .flex()
            // They share the row, as in Safari.
            .flex_1()
            .min_w(least)
            .overflow_hidden()
            .h_full()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .px(px(if has_button { 28. } else { 8. }))
            .rounded(high(TAB) / 2.)
            .text_caption(&style)
            .map(|this| match is_active {
                true => this.bg(c.in_front).text_color(c.text).shadow_xs(),
                false => this.hover(|this| this.bg(c.subtle_hover)),
            })
            // A line tells two of them apart, but not from the one in front, which is told by its ground.
            .when(at > 0 && !is_active && at - 1 != self.active, |this| {
                this.child(div().absolute().left_0().top(px(7.)).bottom(px(7.)).w(px(1.)).bg(c.divider))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    if let Some(at) = this.tabs.iter().position(|tab| tab.id == id) {
                        this.turn_to(at, window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(at) = this.tabs.iter().position(|tab| tab.id == id) {
                        this.tab_menu(at, event.position, window, cx);
                    }
                }),
            )
            .on_aux_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                if event.is_middle_click()
                    && let Some(at) = this.tabs.iter().position(|tab| tab.id == id)
                {
                    this.close(at, window, cx);
                }
            }))
            .on_drag(TabRef, move |_, _, window, cx| {
                cx.global_mut::<Open>().dragged = Some((window.window_handle().window_id(), id));
                let title = title.clone();
                let sign = sign.clone();
                cx.new(|_| DraggedTab { sign, title })
            })
            .drag_over::<TabRef>(move |this, _, _, _| this.bg(c.selected))
            .on_drop(cx.listener(move |this, _: &TabRef, window, cx| {
                let at = this.tabs.iter().position(|tab| tab.id == id).unwrap_or_default();
                this.dropped(at, window, cx);
            }))
            .child(div().relative().flex_none().child(tab.sign.small()))
            .children(has_name.then(|| div().relative().min_w_0().truncate().child(tab.title.clone())))
            .when(!has_button || !has_name, |this| {
                let title = tab.title.clone();
                this.tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            })
            // As in Safari it is at the left, and there once the pointer is on the tab.
            .children(has_button.then(|| {
                div()
                    .absolute()
                    .left(px(5.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .when(has_name, |this| this.opacity(0.).group_hover(group, |this| this.opacity(1.)))
                    .child(
                        div()
                            .id(("close-tab", id))
                            .announced("Close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded_full()
                            .hover(|this| this.bg(style.colors.subtle_pressed))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(at) = this.tabs.iter().position(|tab| tab.id == id) {
                                    this.close(at, window, cx);
                                }
                            }))
                            .child(Icon::Close.size(px(11.))),
                    )
            }))
    }

    /// Lies over the page while a tab from another window is dragged, so that it can be dropped anywhere.
    fn place_for_tab(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = style.colors.clone();
        div()
            .id("place-for-tab")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .pt(px(64.))
            .drag_over::<TabRef>(move |this, _, _, _| this.bg(c.selected))
            .on_drop(cx.listener(|this, _: &TabRef, window, cx| this.dropped(this.tabs.len(), window, cx)))
            .child(
                div()
                    .h(high(34.))
                    .flex()
                    .items_center()
                    .px(px(16.))
                    .on_glass(glass(px(17.)))
                    .text_body(&style)
                    .child(div().relative().child("Drop to open in this window")),
            )
    }

    /// The row of tabs, which the page draws below its tools.
    fn row(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // What is left beside a list, about.
        let room = (window.viewport_size().width - px(300.)) / self.tabs.len() as f32;
        let tabs: Vec<_> = self.tabs.iter().enumerate().map(|(at, tab)| self.tab(at, tab, room, cx)).collect();
        div()
            .id("tabs")
            .flex()
            .size_full()
            .gap(px(4.))
            .pl(px(10.))
            .pr(px(6.))
            // They get narrower to make room for more of them, and after that they can be scrolled.
            .child(
                div()
                    .id("row")
                    .occlude()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h(high(TAB))
                    .rounded(high(TAB) / 2.)
                    .bg(cx.style().colors.control)
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll)
                    .children(tabs),
            )
            .child(
                div()
                    .id("after-tabs")
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(high(TAB))
                    .occlude()
                    .on_drop(cx.listener(|this, _: &TabRef, window, cx| this.dropped(this.tabs.len(), window, cx)))
                    .child(
                        Button::icon_only("new-tab", Icon::Add, "New tab")
                            .on_click(|_, window, cx| new_tab(window, cx)),
                    ),
            )
    }
}

/// What is dragged when somebody drags a tab.
struct TabRef;

impl Render for HubWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.shown().view.clone();
        let here = window.window_handle().window_id();
        let comes = cx.has_active_drag() && cx.global::<Open>().dragged.is_some_and(|(from, _)| from != here);
        let place = comes.then(|| self.place_for_tab(cx));
        let page = turns("tab", page, window, cx);
        frame(div().relative().size_full().child(page).children(place), window, cx)
    }
}

/// Gpui keeps what is dragged within the window where that began, because only that one hears of the pointer. This passes
/// it on to our other windows, as if the pointer were theirs, so that they light up and take what is dropped. A tab that
/// is dropped where no window is gets one of its own.
fn drags_go_on() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, (), window, _| {
            // What was dragged before is over. Whatever shows what is open is drawn again when that is written, so here and
            // below it only is when something changes.
            window.on_mouse_event(|_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && cx.global::<Open>().dragged.is_some() {
                    cx.global_mut::<Open>().dragged = None;
                }
            });
            window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !cx.has_active_drag() {
                    return;
                }
                let at = window.bounds().origin + event.position;
                let under = is_outside(event.position, window).then(|| window_under(at, window, cx)).flatten();
                let over = under.map(|(other, _)| other);
                let before = cx.global::<Open>().over;
                if before != over {
                    cx.global_mut::<Open>().over = over;
                    if let Some(before) = before.filter(|before| *before != window.window_handle()) {
                        leave(before, cx);
                    }
                }
                if let Some((other, position)) = under {
                    let event = MouseMoveEvent { position, ..event.clone() };
                    let _ = other.update(cx, |_, window, cx| {
                        window.dispatch_event(PlatformInput::MouseMove(event), cx);
                    });
                }
            });
            window.on_mouse_event(|event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !cx.has_active_drag() {
                    return;
                }
                // Whatever comes of it, it is over then, also for the windows that showed it on its way.
                cx.defer(|cx| {
                    let open = cx.global_mut::<Open>();
                    (open.dragged, open.over) = (None, None);
                    cx.draw_changed();
                });
                if !is_outside(event.position, window) {
                    return;
                }
                let at = window.bounds().origin + event.position;
                if let Some((other, position)) = window_under(at, window, cx) {
                    let event = MouseUpEvent { position, ..event.clone() };
                    let _ = other.update(cx, |_, window, cx| {
                        window.dispatch_event(PlatformInput::MouseUp(event), cx);
                    });
                } else if let Some((from, id)) = cx.global_mut::<Open>().dragged.take()
                    && let Some(view) = view_of(from, cx)
                {
                    window.defer(cx, move |window, cx| {
                        view.update(cx, |view, cx| {
                            if let Some(tab) = view.tabs.iter().position(|tab| tab.id == id) {
                                view.pull_out(tab, Some(at), window, cx);
                            }
                        });
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// The pointer goes on without this window, so nothing in it may stay lit.
fn leave(window: AnyWindowHandle, cx: &mut App) {
    let _ = window.update(cx, |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseExited(MouseExitEvent::default()), cx);
        window.refresh();
    });
}

fn is_outside(at: Point<Pixels>, window: &Window) -> bool {
    let whole = window.viewport_size();
    at.x < px(0.) || at.y < px(0.) || at.x > whole.width || at.y > whole.height
}

/// Our window at this place on the screen, and where that is in it. Of several, the one that was used last.
fn window_under(at: Point<Pixels>, window: &Window, cx: &mut App) -> Option<(AnyWindowHandle, Point<Pixels>)> {
    let here = window.window_handle();
    let used = cx.global::<Open>().used.clone();
    used.into_iter().rev().filter(|other| *other != here).find_map(|other| {
        let bounds = bounds_of(other, cx)?;
        bounds.contains(&at).then(|| (other, at - bounds.origin))
    })
}

/// What every window has around what it shows: the font, menus, and a few words while the hub does not answer.
pub fn frame(content: impl IntoElement, window: &Window, cx: &App) -> gpui_kit::Div {
    plain_frame(content, window, cx).child(connection_line(cx))
}

/// Shows what somebody can do while the hub does not answer. The app sets it.
pub struct OfflineHelp(pub fn(&mut Window, &mut App));

impl Global for OfflineHelp {}

/// Says that the hub does not answer, and from when everything is. Below the page like the status of any other program,
/// because over it something would be hidden.
pub fn connection_line(cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let is_looking = *cx.global::<HubIs>() == HubIs::Away && Account::is_in(cx);
    let looking = is_looking.then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(28.))
            .px(px(14.))
            .border_t_1()
            .border_color(style.colors.divider)
            .text_caption(&style)
            .child(progress_ring("looking", px(12.), cx))
            .child(div().min_w_0().truncate().child(match last_heard(cx) {
                Some(from) => format!("Can't connect to your hub. Last updated {}. Retrying…", words::at(from)),
                None => "Can't connect to your hub. Retrying…".into(),
            }))
            .children(cx.try_global::<OfflineHelp>().map(|help| {
                let show = help.0;
                Link::new("offline-help", "Help", move |_, window, cx| show(window, cx)).in_text()
            }))
    });
    div().flex_none().w_full().child(smooth("hub-is-away").children(looking))
}

/// The same for a window that says itself how the connection is.
pub fn plain_frame(content: impl IntoElement, window: &Window, cx: &App) -> gpui_kit::Div {
    frame_on(ground(), content, window, cx)
}

/// The same on something else than the [`ground`] of all others.
pub fn frame_on(ground: impl IntoElement, content: impl IntoElement, window: &Window, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .font_family(style.text_font.clone())
        .text_body(&style)
        .capture_any_mouse_down(|_, window, cx| note_use(window, cx))
        .capture_key_down(|_, window, cx| note_use(window, cx))
        .child(ground)
        .child(div().relative().flex_1().min_h_0().w_full().child(content))
        .children(undo::line(window, cx))
        .children(menu_layer(window, cx))
        .child(drags_go_on())
        .child(notice_use())
        .child(glides())
}

/// What a window on the desktop has around what it shows: menus, and a few words about what somebody did in it.
pub fn desktop_frame(content: impl IntoElement, window: &Window, cx: &App) -> gpui_kit::Div {
    div()
        .relative()
        .size_full()
        .capture_any_mouse_down(|_, window, cx| note_use(window, cx))
        .child(content)
        .children(undo::short_line(window, cx))
        .children(menu_layer(window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_window_goes_where_there_is_room() {
        let bounds = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let screen = bounds(0., 0., 2560., 1400.);
        let wanted = size(px(980.), px(720.));
        assert_eq!(roomiest(screen, wanted, &[]).center(), screen.center());
        let mut taken = vec![bounds(100., 100., 1100., 780.)];
        let second = roomiest(screen, wanted, &taken);
        assert!(!second.intersects(&taken[0]), "{second:?}");
        // With no room left it is still on the screen, and not right on top of another one.
        for _ in 0..4 {
            let next = roomiest(screen, wanted, &taken);
            assert_eq!(next.intersect(&screen), next);
            assert!(taken.iter().all(|other| other.origin != next.origin), "{next:?}");
            taken.push(next);
        }
    }
}
