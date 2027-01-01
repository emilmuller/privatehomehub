//! Questions and forms. Each is a small window of its own, so it can be moved away from what it is about, and it is as
//! high as what is in it.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, Bounds, Context, FocusHandle, Global, KeyBinding, Pixels, Point, Pose,
    Role, SharedString, Size, Subscription, TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowId,
    WindowKind, WindowOptions, actions, canvas, div, point, posed, px, size,
};

use crate::{
    ActiveStyle, Button, CheckBox, Kind, Scrolls, Style, StyledText, cancel,
    choose::menu_layer,
    frame::{Says, drag_area},
    glide::glides,
    ground::ground,
    in_front::foremost,
    motion::DIMS,
    smooth::{limit_to_come, take_to_come},
    style::Follows,
    style::wide,
    taskbar::share_taskbar_group,
    turn::Arrival,
    window::{CAN_RISE, close_button, number_of, set_size_and_rise},
    window_icon::share_icon,
    window_options,
};

actions!(dialog, [CloseDialog]);

const KEYS: &str = "Dialog";
const TITLE: Pixels = px(42.);
/// Left and right of what it asks.
const SIDE: Pixels = px(22.);
/// How wide a question is.
const QUESTION: Pixels = px(280.);
/// Whether it draws the line around itself. Elsewhere the system does it, or the page in a browser.
const HAS_LINE: bool = !cfg!(any(target_os = "windows", target_os = "macos", target_family = "wasm"));
/// How much more something can need that people look at for a while.
const ROOM_TO_GROW: Pixels = px(96.);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseDialog, Some(KEYS))]);
}

/// What a dialog shows, and where typing should start. Without the second, it starts in whatever the view gave the focus
/// while it was made.
pub struct Asked {
    view: AnyView,
    focus: Option<FocusHandle>,
}

impl<V: Into<AnyView>> From<V> for Asked {
    fn from(view: V) -> Self {
        Self { view: view.into(), focus: None }
    }
}

impl Asked {
    pub fn focused(view: impl Into<AnyView>, focus: FocusHandle) -> Self {
        Self { view: view.into(), focus: Some(focus) }
    }
}

/// By its title, how high each dialog was the last time, so that it opens at the right size, and how high it can get, so
/// that it opens where there is room for that.
#[derive(Default)]
struct Heights(HashMap<SharedString, Height>);

#[derive(Clone, Copy)]
struct Height {
    now: Pixels,
    most: Pixels,
}

impl Global for Heights {}

/// What each dialog that is open is called.
#[derive(Default)]
struct Titles(HashMap<WindowId, SharedString>);

impl Global for Titles {}

/// The window that each dialog belongs to.
#[derive(Default)]
struct Behind(HashMap<WindowId, AnyWindowHandle>);

impl Global for Behind {}

/// The dialogs that are open, and by its key each of which there is one.
#[derive(Default)]
struct Open(Vec<AnyWindowHandle>, HashMap<SharedString, AnyWindowHandle>);

impl Global for Open {}

#[derive(Clone, PartialEq)]
struct InDialog {
    /// Nobody sees it yet, so it can still go to where there is room for all of it.
    can_rise: bool,
    /// How high everything is that stays in view, such as the title and the buttons. Known once it was drawn.
    around: Option<Pixels>,
}

thread_local! {
    /// How high the [`dialog_content`] is that was drawn last, for the dialog that is being drawn.
    static CONTENT: Cell<Option<Pixels>> = const { Cell::new(None) };
}

/// Whether this is drawn in a dialog or an alert, for something that looks different there.
pub(crate) fn is_in_dialog(window: &Window) -> bool {
    window.surroundings::<InDialog>().is_some()
}

/// The windows that close as soon as somebody goes to another one.
#[derive(Default)]
struct Passing(HashSet<WindowId>);

impl Global for Passing {}

/// Says that this window closes as soon as somebody goes to another one, such as the search. It stays for as long as it
/// [`waits_for_a_dialog`]. What it opens still stands by itself, because on Windows a dialog closes together with the
/// window that it belongs to.
pub fn closes_by_itself(window: &Window, cx: &mut App) {
    let open: Vec<_> = cx.windows().iter().map(|window| window.window_id()).collect();
    let passing = &mut cx.default_global::<Passing>().0;
    passing.retain(|window| open.contains(window));
    passing.insert(window.window_handle().window_id());
}

fn closes_when_left(window: AnyWindowHandle, cx: &App) -> bool {
    cx.try_global::<Passing>().is_some_and(|passing| passing.0.contains(&window.window_id()))
}

/// How many dialogs each window waits for.
#[derive(Default)]
struct Waiting(HashMap<WindowId, usize>);

impl Global for Waiting {}

/// Whether somebody has to answer a dialog of this window before they go on with it.
pub fn waits_for_a_dialog(window: &Window, cx: &App) -> bool {
    cx.try_global::<Waiting>().is_some_and(|waiting| waiting.0.contains_key(&window.window_handle().window_id()))
}

/// How long it takes until the system has decided which window is in front after a dialog. On X11, each window under the
/// pointer is that for an instant.
const SETTLES: Duration = Duration::from_millis(200);

/// Makes a window wait for this dialog until that is closed.
fn holds_up(window: AnyWindowHandle, cx: &mut Context<DialogWindow>) {
    // The window may be the one that something is being done to.
    let draw = move |cx: &mut App| cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.draw_changed())));
    *cx.default_global::<Waiting>().0.entry(window.window_id()).or_default() += 1;
    draw(cx);
    let goes_on = move |cx: &mut App| {
        let waiting = &mut cx.default_global::<Waiting>().0;
        if let Some(dialogs) = waiting.get_mut(&window.window_id()) {
            *dialogs -= 1;
            if *dialogs == 0 {
                waiting.remove(&window.window_id());
            }
        }
        draw(cx);
    };
    cx.on_release(move |_, cx| {
        if !closes_when_left(window, cx) {
            return goes_on(cx);
        }
        // Otherwise the system would choose who comes next, and the window would close.
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.activate_window())));
        cx.spawn(async move |cx| {
            cx.background_executor().timer(SETTLES).await;
            cx.update(goes_on);
        })
        .detach();
    })
    .detach();
}

/// Makes a window darker while it waits for a dialog, so that everybody sees where the answer is wanted.
pub(crate) fn waiting_veil(window: &Window, cx: &App) -> Option<AnyElement> {
    /// As much as on a Mac.
    const DARK: f32 = 0.2;
    cx.try_global::<Waiting>()?;
    // Most of these windows is air around what one sees.
    if closes_when_left(window.window_handle(), cx) {
        return None;
    }
    let veil = waits_for_a_dialog(window, cx).then(|| {
        let veil = div().size_full().bg(gpui_kit::black().opacity(DARK));
        posed("veil", veil).comes(Pose::AWAY, DIMS).goes(Pose::AWAY, DIMS)
    });
    // This one stays, so that the veil has something to leave from.
    let place = div().id("waiting").absolute().inset_0().children(veil);
    Some(foremost(place, 3).into_any_element())
}

/// Opens a dialog. The window it belongs to waits until it is closed.
///
/// `make` makes the view, in the window of the dialog. The view draws everything under the title, its buttons included.
/// [`dialog_buttons`] puts those in the order of the platform.
pub fn open_dialog<A: Into<Asked>>(
    title: impl Into<SharedString>,
    width: Pixels,
    make: impl FnOnce(&mut Window, &mut App) -> A + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    open(title.into(), width, Look::Dialog, make, window, cx);
}

/// The same for something that people look at or fill in while they go on using the app, such as an event.
pub fn open_beside<A: Into<Asked>>(
    title: impl Into<SharedString>,
    width: Pixels,
    make: impl FnOnce(&mut Window, &mut App) -> A + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    open(title.into(), width, Look::Beside, make, window, cx);
}

/// The same for something that there is one of, whatever `key` says that is. Whoever asks for it again gets the one that
/// is open already.
pub fn open_one_beside<A: Into<Asked>>(
    key: impl Into<SharedString>,
    title: impl Into<SharedString>,
    width: Pixels,
    make: impl FnOnce(&mut Window, &mut App) -> A + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let key = key.into();
    let open_now = cx.default_global::<Open>().1.get(&key).copied();
    if open_now.is_some_and(|open| open.update(cx, |_, window, _| window.activate_window()).is_ok()) {
        return;
    }
    let make = move |window: &mut Window, cx: &mut App| {
        let handle = window.window_handle();
        cx.default_global::<Open>().1.insert(key, handle);
        make(window, cx)
    };
    open(title.into(), width, Look::Beside, make, window, cx);
}

/// Says how high a dialog can get before it opens. Without that, there is only sure to be room for what it showed the last
/// time, because it opens where whatever it belongs to is and stays there. No dialog gets higher than the screen.
pub fn expect_height(title: impl Into<SharedString>, height: Pixels, cx: &mut App) {
    cx.default_global::<Heights>().0.entry(title.into()).or_insert(Height { now: height, most: height });
}

/// Remembers that a dialog wants to be this much higher than it can get where it is.
fn expect_more(more: Pixels, window: &Window, cx: &mut App) {
    let title = cx.try_global::<Titles>().and_then(|titles| titles.0.get(&window.window_handle().window_id())).cloned();
    if more > px(0.)
        && let Some(title) = title
        && let Some(height) = cx.default_global::<Heights>().0.get_mut(&title)
    {
        height.most = height.most.max(window.viewport_size().height + more);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Dialog,
    /// Other windows can be used while it is open.
    Beside,
    /// Without a title bar. It shows its title itself, and is answered with its buttons.
    Question,
}

fn open<A: Into<Asked>>(
    title: SharedString,
    width: Pixels,
    look: Look,
    make: impl FnOnce(&mut Window, &mut App) -> A + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let width = wide(width.into());
    let kind = match look {
        Look::Beside => WindowKind::Floating,
        _ if closes_when_left(window.window_handle(), cx) => WindowKind::Floating,
        Look::Dialog | Look::Question => WindowKind::Dialog,
    };
    // The first time nobody knows how high it will be, so it leaves room to grow.
    let known = cx.default_global::<Heights>().0.get(&title).copied();
    let display = window.display(cx);
    let screen = display.as_ref().map(|display| display.visible_bounds().inset(px(8.)));
    let now = known.map(|height| screen.map_or(height.now, |screen| height.now.min(screen.size.height)));
    let whole = size(width, now.unwrap_or(px(320.)));
    let around = window.bounds();
    let up = now.map_or(around.size.height * 0.38, |now| now / 2.);
    let mut origin = point(around.center().x - width / 2., around.center().y - up);
    if let Some(screen) = screen {
        // Nobody can move it up later, when something more comes into it.
        let to_grow = if look == Look::Beside { ROOM_TO_GROW } else { px(0.) };
        let height = known.map_or(px(720.), |height| height.most + to_grow).min(screen.size.height);
        // Something small is next to what was clicked, and does not cover it.
        let pointer = window.mouse_position();
        if kind == WindowKind::Floating && Bounds::new(Point::default(), around.size).contains(&pointer) {
            let (clicked, away) = (around.origin + pointer, px(24.));
            origin = clicked + point(away, px(-60.));
            if origin.x + width > screen.right() && clicked.x - away - width >= screen.left() {
                origin.x = clicked.x - away - width;
            }
        }
        origin.x = origin.x.min(screen.right() - width).max(screen.left());
        origin.y = origin.y.min(screen.bottom() - height).max(screen.top());
    }
    let belongs_to = window.window_handle();
    let behind = (look != Look::Beside).then_some(belongs_to);
    let (from, number) = (belongs_to.window_id(), number_of(window));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
        titlebar: Some(TitlebarOptions {
            title: Some(title.clone()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(14.))),
        }),
        app_owns_titlebar_drag: true,
        kind,
        is_resizable: false,
        is_minimizable: false,
        display_id: display.map(|display| display.id()),
        window_decorations: Some(WindowDecorations::Client),
        // It shows itself once it has what it asked the hub for and knows how high that is, so nobody sees it change its
        // size.
        show: false,
        ..window_options()
    };
    // An alert asks nothing of the hub.
    let arrival = (look != Look::Question).then(|| Arrival::new(cx));
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        // The system lists it with the others of the same app, unless it holds one of them up.
        if behind.is_none() {
            share_taskbar_group(number, window);
            share_icon(from, window, cx);
        }
        let Asked { view, focus } = make(window, cx).into();
        cx.new(|cx| {
            if let Some(behind) = behind {
                holds_up(behind, cx);
            }
            let id = window.window_handle().window_id();
            cx.default_global::<Behind>().0.insert(id, belongs_to);
            cx.on_release(move |_, cx| {
                cx.default_global::<Behind>().0.remove(&id);
            })
            .detach();
            DialogWindow::new(title, look, view, focus, window, cx)
        })
    });
    cx.spawn(async move |cx| {
        let (handle, dialog) = match opening.await {
            Ok((handle, dialog)) => (handle, dialog.downgrade()),
            Err(error) => return tracing::error!(%error, "a dialog could not be opened"),
        };
        cx.update(|cx| cx.default_global::<Open>().0.push(handle));
        let Some(arrival) = arrival else { return };
        arrival.complete(cx).await;
        // It may be closed again by now.
        let _ = handle.update(cx, |_, window, cx| {
            const DRAWS: u32 = 3;
            // The system asks nothing of a window that nobody sees yet. The first time only says how much room there is.
            for _ in 0..DRAWS {
                let is_shown = dialog.update(cx, |dialog, cx| {
                    dialog.has_arrived = true;
                    cx.notify();
                    dialog.is_shown.get()
                });
                if !matches!(is_shown, Ok(false)) {
                    break;
                }
                window.draw(cx).clear(cx);
            }
        });
    })
    .detach();
}

/// Closes the dialog that this is the window of.
pub fn close_dialog(window: &mut Window, _: &mut App) {
    window.remove_window();
}

/// Closes the dialog that this is the window of, and goes on in the window that it belongs to, such as with the next dialog.
///
/// The next one can't belong to this one, because on Windows both would close then.
pub fn close_dialog_then(window: &mut Window, cx: &mut App, next: impl FnOnce(&mut Window, &mut App) + 'static) {
    /// How often it looks, for a second at most. By then, somebody has gone to another app.
    const LOOKS: u32 = 50;
    let behind = cx.default_global::<Behind>().0.get(&window.window_handle().window_id()).copied();
    window.remove_window();
    let Some(behind) = behind else { return };
    cx.spawn(async move |cx| {
        // A dialog belongs to whatever is in front when it opens, and the system takes a moment to change that.
        for _ in 0..LOOKS {
            if !matches!(behind.update(cx, |_, window, _| window.is_window_active()), Ok(false)) {
                break;
            }
            cx.background_executor().timer(Duration::from_millis(20)).await;
        }
        // It may be closed by now.
        let _ = behind.update(cx, |_, window, cx| next(window, cx));
    })
    .detach();
}

/// Closes all of them, because whoever they are for has left.
pub fn close_dialogs(cx: &mut App) {
    for dialog in std::mem::take(&mut cx.default_global::<Open>().0) {
        // The dialog may be the one that asks.
        cx.defer(move |cx| drop(dialog.update(cx, |_, window, _| window.remove_window())));
    }
}

struct DialogWindow {
    title: SharedString,
    look: Look,
    view: AnyView,
    here: FocusHandle,
    /// Whether it has what it asked the hub for, or has waited long enough.
    has_arrived: bool,
    /// Whether it was measured and can be seen.
    is_shown: Rc<Cell<bool>>,
    /// See [`InDialog::around`].
    around: Rc<Cell<Option<Pixels>>>,
    _follows: Follows,
    _returns: Subscription,
}

impl DialogWindow {
    fn new(
        title: SharedString,
        look: Look,
        view: AnyView,
        focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let here = cx.focus_handle();
        let focus = focus.or_else(|| window.focused(cx));
        window.focus(focus.as_ref().unwrap_or(&here), cx);
        // What had it may be gone after the first step. Without it, Escape would not be heard.
        let _returns = cx.on_focus_lost(window, |this, window, cx| window.focus(&this.here, cx));
        let id = window.window_handle().window_id();
        cx.default_global::<Titles>().0.insert(id, title.clone());
        cx.on_release(move |_, cx| drop(cx.default_global::<Titles>().0.remove(&id))).detach();
        Self {
            title,
            look,
            view,
            here,
            has_arrived: look == Look::Question,
            is_shown: Rc::default(),
            around: Rc::default(),
            _follows: Style::follow_system(window, cx),
            _returns,
        }
    }
}

/// How high it can get. It stays where it is once somebody sees it, so it only grows as far as the screen goes below it.
/// Somebody who has moved it further down keeps what they saw.
fn most(can_rise: bool, window: &Window, cx: &App) -> Pixels {
    let Some(display) = window.display(cx) else { return px(720.) };
    let whole = display.visible_bounds().size.height - px(16.);
    if can_rise { whole } else { below(window, cx).max(window.viewport_size().height).min(whole) }
}

/// How high it can get where it is.
fn below(window: &Window, cx: &App) -> Pixels {
    let bottom = window.display(cx).map(|display| display.visible_bounds().bottom());
    bottom.map_or(px(720.), |bottom| bottom - px(8.) - window.bounds().top())
}

impl Render for DialogWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let title = self.title.clone();
        // Other windows are none of its business.
        take_to_come();
        CONTENT.take();
        let can_rise = CAN_RISE && !self.is_shown.get();
        let most = most(can_rise, window, cx);
        let (has_arrived, is_shown) = (self.has_arrived, self.is_shown.clone());
        let (this, around) = (cx.weak_entity(), self.around.clone());
        // Tells how high everything is, and makes the window fit.
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, cx| {
                // It makes room at once for what glides open, and only gives it back when that is done.
                let to_come = take_to_come();
                if !has_arrived {
                    return;
                }
                if let Some(content) = CONTENT.take() {
                    let (before, now) = (around.get(), bounds.size.height - content);
                    if before.is_none_or(|before| (before - now).abs() > px(0.5)) {
                        around.set(Some(now));
                        window.defer(cx, move |_, cx| drop(this.update(cx, |_, cx| cx.notify())));
                        // The content may get more room than it has now.
                        if before.is_none() {
                            return;
                        }
                    }
                }
                let wanted = (bounds.size.height + to_come).ceil().min(most);
                let now = window.viewport_size();
                // Nobody sees a pixel too many, but one too few already shows a scroll bar.
                let is_off = now.height - wanted > px(1.) || wanted - now.height > px(0.5);
                if to_come >= px(0.) && is_off {
                    let heights = &mut cx.default_global::<Heights>().0;
                    let height = heights.entry(title).or_insert(Height { now: wanted, most: wanted });
                    *height = Height { now: wanted, most: height.most.max(wanted) };
                    window.defer(cx, move |window, cx| {
                        let up = if can_rise { wanted - below(window, cx) } else { px(0.) };
                        set_size_and_rise(size(now.width, wanted), up.max(px(0.)), window, cx);
                    });
                }
                if !is_shown.replace(true) {
                    window.defer(cx, |window, _| window.activate_window());
                }
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0();
        let bar = (self.look != Look::Question).then(|| {
            div()
                .relative()
                .flex()
                .flex_none()
                .h(TITLE)
                .child(drag_area())
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .justify_center()
                        // As much on both sides, so that it is in the middle of the window.
                        .px(px(48.))
                        .child(div().text_subtitle(&style).truncate().child(self.title.clone())),
                )
                .children(
                    close_button(window, cx).map(|button| div().absolute().top_0().right_0().h_full().child(button)),
                )
        });
        let content = div()
            .relative()
            .child(Says(InDialog { can_rise, around: self.around.get() }, self.view.clone().into_any_element()));
        let content = match self.look {
            Look::Question => content.p(px(17.)),
            Look::Dialog | Look::Beside => content.px(SIDE).pt(px(8.)).pb(px(20.)),
        };
        let whole = div()
            .id("dialog")
            .role(Role::Dialog)
            .aria_label(self.title.clone())
            .key_context(KEYS)
            .track_focus(&self.here)
            .on_action(cx.listener(|_, _: &CloseDialog, window, cx| {
                // A list that is open inside of it goes first, and then a question.
                if !window.has_active_dialog(cx) && !cancel(window, cx) {
                    window.remove_window();
                }
            }))
            .size_full()
            .scrolls()
            .font_family(style.text_font.clone())
            .text_body(&style)
            .when(HAS_LINE, |this| this.border_1().border_color(cx.theme().border))
            .child(div().relative().flex().flex_col().w_full().children(bar).child(content).child(measure));
        // Lists that open are not part of what is measured or scrolls.
        div()
            .relative()
            .size_full()
            .child(glides())
            .child(ground())
            .child(drag_area())
            .child(whole)
            .children(menu_layer(window, cx))
    }
}

/// The title, the buttons and a line that says what went wrong, about.
pub const AROUND_DIALOG: Pixels = px(170.);

/// How much room there is for what a dialog asks: as wide as it is, and as high as the screen lets it grow.
pub fn dialog_room(window: &Window, cx: &App) -> Size<Pixels> {
    let can_rise = window.surroundings::<InDialog>().is_some_and(|dialog| dialog.can_rise);
    let height = most(can_rise, window, cx) - AROUND_DIALOG;
    let line = if HAS_LINE { px(1.) } else { px(0.) };
    size(window.viewport_size().width - (SIDE + line) * 2., height)
}

/// What a dialog asks. Scrolls if the screen is too small for it, so that the buttons under it always stay in view.
pub fn dialog_content(content: impl IntoElement, window: &Window, cx: &App) -> impl IntoElement {
    dialog_content_above(px(0.), content, window, cx)
}

/// The same if something else stays in view under it besides the buttons, which is about this high. That only counts until
/// the dialog knows it.
pub fn dialog_content_above(under: Pixels, content: impl IntoElement, window: &Window, cx: &App) -> impl IntoElement {
    let around = window.surroundings::<InDialog>().and_then(|dialog| dialog.around);
    let most = dialog_room(window, cx).height + around.map_or(-under, |around| AROUND_DIALOG - around);
    // What still opens in there makes the window no higher than this.
    let limit = canvas(
        move |bounds, _, _| {
            CONTENT.set(Some(bounds.size.height));
            limit_to_come(most - bounds.size.height);
        },
        |_, (), _, _| (),
    );
    // Where some of it is out of sight, the next one opens where there is room for all of it.
    let whole = canvas(move |bounds, window, cx| expect_more(bounds.size.height - most, window, cx), |_, (), _, _| ());
    // Rings around whatever has the focus need a little room at the sides.
    let content = div().relative().child(content).child(whole.absolute().inset_0());
    let content = div().id("dialog-content").max_h(most).px(px(6.)).scrolls().child(content);
    div().relative().mx(px(-6.)).child(content).child(limit.absolute().inset_0())
}

/// The buttons at the end of a dialog: `main` does it and is the last one, `other` leaves it. `aside` stands on the
/// opposite side.
pub fn dialog_buttons(
    main: impl IntoElement,
    other: impl IntoElement,
    aside: Option<gpui_kit::AnyElement>,
    _: &App,
) -> impl IntoElement {
    let row = div().flex().items_center().gap(px(8.)).pt(px(8.));
    row.children(aside).child(div().flex_1()).child(other).child(main)
}

/// Asks before something that others notice or that cannot be undone.
pub struct Sure {
    title: SharedString,
    words: SharedString,
    yes: SharedString,
    no: SharedString,
    stress: Stress,
    act: Rc<dyn Fn(bool, &mut App)>,
    /// Further ways to say yes, below the first one.
    more: Vec<(SharedString, Rc<dyn Fn(&mut App)>)>,
    /// What the other button does, if it does not only close the question.
    instead: Option<Rc<dyn Fn(&mut App)>>,
    /// Whether they do not want to be asked again, which `act` hears. None where they always are.
    never_again: Option<bool>,
}

/// What stands out in a question.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stress {
    Yes,
    /// Yes, and that something is lost with it.
    Loss,
    /// What most people should choose.
    No,
}

impl Sure {
    fn new(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: impl Into<SharedString>,
        no: impl Into<SharedString>,
        stress: Stress,
        act: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            words: words.into(),
            yes: yes.into(),
            no: no.into(),
            stress,
            act: Rc::new(move |_, cx| act(cx)),
            more: Vec::new(),
            instead: None,
            never_again: None,
        }
    }

    fn open(self, window: &mut Window, cx: &mut App) {
        open(self.title.clone(), QUESTION, Look::Question, |_, cx| cx.new(|_| self), window, cx);
    }

    /// `yes` says what happens, such as “Leave”, and not only yes.
    pub fn ask(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: impl Into<SharedString>,
        no: impl Into<SharedString>,
        act: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::new(title, words, yes, no, Stress::Yes, act).open(window, cx);
    }

    /// The same for something that people do again and again, such as a tick each day. They can say that they do not want
    /// to be asked again, which `act` hears with the answer.
    pub fn ask_until_told(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: impl Into<SharedString>,
        act: impl Fn(bool, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let asked = Self::new(title, words, yes, "Cancel", Stress::Yes, |_| {});
        Self { act: Rc::new(act), never_again: Some(false), ..asked }.open(window, cx);
    }

    /// The same where both are something to do. Whoever only closes the question has not decided.
    pub fn either(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        (yes, act): (impl Into<SharedString>, impl Fn(&mut App) + 'static),
        (no, instead): (impl Into<SharedString>, impl Fn(&mut App) + 'static),
        window: &mut Window,
        cx: &mut App,
    ) {
        let asked = Self::new(title, words, yes, no, Stress::Yes, act);
        Self { instead: Some(Rc::new(instead)), ..asked }.open(window, cx);
    }

    /// The same where there are several ways to do it, such as for one event or for all that repeat. `act` hears which of
    /// the `ways` it is. They are red when something is lost with each of them.
    pub fn which(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        (ways, is_loss): (&[&'static str], bool),
        act: impl Fn(usize, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let act = Rc::new(act);
        let way = |(index, way): (usize, &&'static str)| -> (SharedString, Rc<dyn Fn(&mut App)>) {
            let act = act.clone();
            ((*way).into(), Rc::new(move |cx| act(index, cx)))
        };
        let mut ways = ways.iter().enumerate().map(way);
        let Some((yes, first)) = ways.next() else { return };
        let stress = if is_loss { Stress::Loss } else { Stress::Yes };
        let asked = Self::new(title, words, yes, "Cancel", stress, move |cx| first(cx));
        Self { more: ways.collect(), ..asked }.open(window, cx);
    }

    /// The same for something that nobody can bring back. `yes` is red, and the other button cancels.
    pub fn lose(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: impl Into<SharedString>,
        act: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::new(title, words, yes, "Cancel", Stress::Loss, act).open(window, cx);
    }

    /// What happens after the answer in the view that asks, for all of these questions. It goes on in its own window, such
    /// as a dialog that closes together with what it was about.
    pub fn then<V: 'static, F: Fn(&mut V, &mut Window, &mut Context<V>) + 'static>(
        act: F,
        window: &Window,
        cx: &Context<V>,
    ) -> impl Fn(&mut App) + use<V, F> {
        let (this, place) = (cx.weak_entity(), window.window_handle());
        move |cx| {
            let _ = place.update(cx, |_, window, cx| this.update(cx, |this, cx| act(this, window, cx)));
        }
    }

    /// The same for something that is most likely a mistake, so that `no` is what stands out.
    pub fn warn(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: &'static str,
        no: &'static str,
        act: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::new(title, words, yes, no, Stress::No, act).open(window, cx);
    }
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (act, never_again) = (self.act.clone(), self.never_again);
        let yes = Button::new("yes", self.yes.clone()).on_click(move |_, window, cx| {
            close_dialog(window, cx);
            act(never_again == Some(true), cx);
        });
        let instead = self.instead.clone();
        let no = Button::new("no", self.no.clone()).on_click(move |_, window, cx| {
            close_dialog(window, cx);
            if let Some(instead) = &instead {
                instead(cx);
            }
        });
        let (yes, no) = match self.stress {
            Stress::Yes => (yes.kind(Kind::Primary), no),
            Stress::Loss => (yes.kind(Kind::Danger), no),
            // What stands out is always the last one.
            Stress::No => (no.kind(Kind::Primary), yes),
        };
        let more = self.more.iter().enumerate().map(|(index, (words, act))| {
            let act = act.clone();
            let button = Button::new(("way", index), words.clone()).on_click(move |_, window, cx| {
                close_dialog(window, cx);
                act(cx);
            });
            if self.stress == Stress::Loss { button.kind(Kind::Danger) } else { button }
        });
        let more: Vec<_> = more.collect();
        let style = cx.style();
        let button = |button: Button| div().flex_1().min_w_0().child(button.wide());
        // More than two stand below each other, and the one that cancels is the last.
        let buttons = match more.is_empty() {
            true => div().flex().gap(px(8.)).child(button(no)).child(button(yes)),
            false => {
                let all = [yes].into_iter().chain(more).chain([no]);
                div().flex().flex_col().gap(px(6.)).children(all.map(Button::wide))
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            // The words begin where the round ends of the buttons are full.
            .child(div().px(px(7.)).text_strong(&style).child(self.title.clone()))
            // A long list scrolls, so that the buttons stay in sight.
            .child(
                div()
                    .id("words")
                    .max_h(px(360.))
                    .scrolls()
                    .child(div().px(px(7.)).text_body(&style).child(self.words.clone())),
            )
            .children(never_again.map(|is_on| {
                let turn = cx.listener(|this, is_on: &bool, _, cx| {
                    this.never_again = Some(*is_on);
                    cx.notify();
                });
                let ask = CheckBox::new("never-again", "Don't ask again", is_on, move |is_on, window, cx| {
                    turn(&is_on, window, cx)
                });
                div().px(px(7.)).pt(px(6.)).child(ask)
            }))
            .child(buttons.pt(px(10.)))
    }
}
