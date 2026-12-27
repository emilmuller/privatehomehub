//! Several windows in one page.
//!
//! The first window fills the page. Every further one is a box above it with a canvas of its own. Somebody can move it by
//! what the app calls its title bar, and resize it at its edges. How a box looks is up to the page: it has the class
//! `gpui-window`, `data-kind` says which kind it is, and `data-shown`, `data-see-through` and
//! `data-maximized` are there while they are true. On a page that is too narrow for boxes, such as that of a phone, the
//! windows fill it, and go back to their boxes once there is room.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gpui::{AnyWindowHandle, Bounds, Pixels, Point, ResizeEdge, Size, WindowKind, WindowParams, point, px, size};
use wasm_bindgen::prelude::*;

use crate::{events::EventListenerHandle, window::WebWindowInner};

/// How much of a window stays in the page, so that somebody can get hold of it again.
const IN_REACH: Pixels = px(48.);

/// What somebody types stays this far above the keyboard of a phone.
const AROUND_CARET: Pixels = px(12.);
/// How far inside and outside of an edge it can be taken.
const EDGE: f32 = 5.;
/// A window without a smallest size gets no smaller than this.
const SMALLEST: Size<Pixels> = size(px(160.), px(80.));
/// A page narrower than this has no room for windows in boxes.
const ROOM_FOR_BOXES: Pixels = px(700.);

/// What draws the windows after the first one.
pub(crate) enum Further {
    /// All windows share what the first one draws with.
    Shared,
    /// In WebGL, everything belongs to one canvas. Making the next takes a while, so there are always some ahead.
    Each(Vec<crate::platform::PreparedWebWindow>),
}

/// The windows that are open, the one in front last.
#[derive(Default)]
pub(crate) struct Stack {
    open: RefCell<Vec<Open>>,
    /// The one that gets the keys.
    active: Cell<Option<AnyWindowHandle>>,
    /// Whether the windows will hear about another active one.
    tells: Cell<bool>,
}

struct Open {
    handle: AnyWindowHandle,
    is_popup: bool,
    /// The window that waits until this one is closed.
    holds_up: Option<AnyWindowHandle>,
    window: Weak<WebWindowInner>,
}

impl Stack {
    pub(crate) fn is_empty(&self) -> bool {
        self.open.borrow().is_empty()
    }

    pub(crate) fn active(&self) -> Option<AnyWindowHandle> {
        self.active.get()
    }

    pub(crate) fn add(&self, handle: AnyWindowHandle, kind: &WindowKind, window: &Rc<WebWindowInner>) {
        let holds_up = if matches!(kind, WindowKind::Dialog) { self.active.get() } else { None };
        let is_popup = matches!(kind, WindowKind::PopUp);
        self.open.borrow_mut().push(Open { handle, is_popup, holds_up, window: Rc::downgrade(window) });
        self.put_in_order();
    }

    /// Puts a window away until it is activated again.
    pub(crate) fn put_away(self: &Rc<Self>, handle: AnyWindowHandle) {
        if let Some(window) = self.open.borrow().iter().find(|open| open.handle == handle)
            && let Some(frame) = window.window.upgrade().as_ref().and_then(|window| window.frame.as_ref())
        {
            frame.hide();
        }
        if self.active.get() == Some(handle) {
            self.active.set(None);
            self.activate_next(None);
        }
    }

    /// Takes a closed window away. The one that waited for it is next, or the one in front.
    pub(crate) fn remove(self: &Rc<Self>, handle: AnyWindowHandle) {
        let waited = {
            let mut open = self.open.borrow_mut();
            let Some(at) = open.iter().position(|open| open.handle == handle) else { return };
            open.remove(at).holds_up
        };
        if self.active.get() != Some(handle) {
            return;
        }
        self.active.set(None);
        self.activate_next(waited);
    }

    /// Activates the one that `waited`, or the one in front.
    fn activate_next(self: &Rc<Self>, waited: Option<AnyWindowHandle>) {
        let next = waited.filter(|waited| self.is_open(*waited)).or_else(|| {
            let open = self.open.borrow();
            open.iter().rev().find(|open| !open.is_popup && open.is_shown()).map(|open| open.handle)
        });
        if let Some(next) = next {
            self.activate(next);
        }
    }

    fn is_open(&self, handle: AnyWindowHandle) -> bool {
        self.open.borrow().iter().any(|open| open.handle == handle)
    }

    /// The dialog that this window waits for.
    pub(crate) fn waits_for(&self, handle: AnyWindowHandle) -> Option<AnyWindowHandle> {
        self.open.borrow().iter().find(|open| open.holds_up == Some(handle)).map(|open| open.handle)
    }

    /// Brings a window to the front, or the dialog that it waits for.
    pub(crate) fn activate(self: &Rc<Self>, handle: AnyWindowHandle) {
        let mut first = handle;
        while let Some(dialog) = self.waits_for(first) {
            first = dialog;
        }
        // A dialog comes with the window that it belongs to.
        let mut comes = vec![first];
        while let Some(behind) = self.holds_up(comes[comes.len() - 1]) {
            comes.push(behind);
        }
        {
            let mut open = self.open.borrow_mut();
            for window in open.iter().filter(|open| comes.contains(&open.handle)) {
                if let Some(frame) = window.window.upgrade().as_ref().and_then(|window| window.frame.as_ref()) {
                    frame.show();
                }
            }
            let rank = |open: &Open| comes.iter().rev().position(|comes| *comes == open.handle).map_or(0, |at| at + 1);
            open.sort_by_key(rank);
        }
        self.put_in_order();
        if self.active.replace(Some(first)) != Some(first) {
            self.tell_soon();
        }
    }

    fn holds_up(&self, handle: AnyWindowHandle) -> Option<AnyWindowHandle> {
        self.open.borrow().iter().find(|open| open.handle == handle)?.holds_up
    }

    fn put_in_order(&self) {
        for (at, open) in self.open.borrow().iter().enumerate() {
            let above = if open.is_popup { 1000 } else { 0 };
            if let Some(frame) = open.window.upgrade().as_ref().and_then(|window| window.frame.as_ref()) {
                frame.set("z-index", &(above + at + 1).to_string());
            }
        }
    }

    /// Tells the windows which of them is active, after whatever goes on now. It may be the app that asked for it, and the
    /// app cannot hear anything meanwhile.
    fn tell_soon(self: &Rc<Self>) {
        if self.tells.replace(true) {
            return;
        }
        let this = self.clone();
        wasm_bindgen_futures::spawn_local(async move {
            this.tells.set(false);
            let open: Vec<_> = this.open.borrow().iter().filter_map(|open| open.window.upgrade()).collect();
            // First the one that no longer is.
            let (is, was): (Vec<_>, Vec<_>) = open.into_iter().partition(|window| window.is_in_front());
            for window in was.iter().chain(&is) {
                window.refresh_active_status();
            }
            for window in is {
                window.take_keys();
            }
        });
    }
}

impl Open {
    fn is_shown(&self) -> bool {
        self.window.upgrade().is_some_and(|window| window.frame.as_ref().is_none_or(Frame::is_shown))
    }
}

/// The box around a window that does not fill the page.
pub(crate) struct Frame {
    element: web_sys::HtmlElement,
    smallest: Size<Pixels>,
    is_resizable: bool,
    /// Whether it is one that somebody works in, and nothing that lies above one.
    is_usual: bool,
    /// Where it goes back to when it no longer fills the page.
    before: Cell<Option<Bounds<Pixels>>>,
    /// The same for as long as the page has no room for its box.
    without_room: Cell<Option<Bounds<Pixels>>>,
    is_dialog: bool,
    /// Where a dialog belongs that is higher up now, because a keyboard would cover it there.
    pushed_from: Cell<Option<Point<Pixels>>>,
    /// Where in the window somebody holds it while they move it.
    held_at: Cell<Option<Point<Pixels>>>,
    is_shown: Cell<bool>,
}

impl Frame {
    pub(crate) fn new(
        document: &web_sys::Document,
        canvas: &web_sys::HtmlCanvasElement,
        params: &WindowParams,
    ) -> anyhow::Result<Self> {
        let failed = |error: JsValue| anyhow::anyhow!("the page has no room for a window: {error:?}");
        let element: web_sys::HtmlElement = document.create_element("div").map_err(failed)?.unchecked_into();
        element.set_class_name("gpui-window");
        let kind = match params.kind {
            WindowKind::Dialog => "dialog",
            WindowKind::PopUp => "popup",
            _ => "window",
        };
        element.set_attribute("data-kind", kind).map_err(failed)?;
        element.append_child(canvas).map_err(failed)?;
        document.body().ok_or_else(|| anyhow::anyhow!("no body"))?.append_child(&element).map_err(failed)?;
        canvas.style().set_property("border-radius", "inherit").map_err(failed)?;
        let this = Self {
            element,
            smallest: params.window_min_size.unwrap_or(SMALLEST),
            is_resizable: params.is_resizable,
            is_usual: !matches!(params.kind, WindowKind::Dialog | WindowKind::PopUp),
            before: Cell::new(None),
            without_room: Cell::new(None),
            is_dialog: matches!(params.kind, WindowKind::Dialog),
            pushed_from: Cell::new(None),
            held_at: Cell::new(None),
            is_shown: Cell::new(params.show),
        };
        this.set("position", "fixed");
        this.set("visibility", if params.show { "visible" } else { "hidden" });
        this.mark("data-shown", params.show);
        Ok(this)
    }

    fn set(&self, property: &str, value: &str) {
        if let Err(error) = self.element.style().set_property(property, value) {
            log::warn!("a window has no {property}: {error:?}");
        }
    }

    fn mark(&self, name: &str, is: bool) {
        if let Err(error) = self.element.toggle_attribute_with_force(name, is) {
            log::warn!("a window has no {name}: {error:?}");
        }
    }

    pub(crate) fn see_through(&self, is: bool) {
        self.mark("data-see-through", is);
    }

    pub(crate) fn call(&self, title: &str) {
        self.element.set_attribute("aria-label", title).ok();
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.is_shown.get()
    }

    pub(crate) fn show(&self) {
        if !self.is_shown.replace(true) {
            self.set("visibility", "visible");
            self.mark("data-shown", true);
        }
    }

    fn hide(&self) {
        if self.is_shown.replace(false) {
            self.set("visibility", "hidden");
            self.mark("data-shown", false);
        }
    }

    pub(crate) fn is_maximized(&self) -> bool {
        self.before.get().is_some() || self.without_room.get().is_some()
    }

    /// Whether somebody can put it away. A dialog waits for an answer.
    pub(crate) fn can_go(&self) -> bool {
        self.is_usual && self.has_room()
    }

    /// Whether somebody can choose if it fills the page.
    pub(crate) fn has_room(&self) -> bool {
        self.without_room.get().is_none()
    }

    /// Where it belongs with this much room, if it is at `bounds` now.
    fn fits(&self, bounds: Bounds<Pixels>, room: Bounds<Pixels>) -> Bounds<Pixels> {
        let has_room = !self.is_usual || room.size.width >= ROOM_FOR_BOXES;
        let was = self.without_room.take();
        self.without_room.set(if has_room { None } else { was.or(Some(bounds)) });
        self.mark("data-maximized", self.is_maximized());
        if self.is_maximized() {
            return room;
        }
        let bounds = was.unwrap_or(bounds);
        if !self.is_dialog {
            return in_reach(bounds, room);
        }
        let belongs = self.pushed_from.take().unwrap_or(bounds.origin);
        let top = belongs.y.min(room.bottom() - bounds.size.height).max(room.top());
        self.pushed_from.set(Some(belongs).filter(|belongs| belongs.y != top));
        in_reach(Bounds::new(point(belongs.x, top), bounds.size), room)
    }

    /// Where it opens: where it wants to, as far as the page goes.
    pub(crate) fn opens_at(&self, params: &WindowParams, browser_window: &web_sys::Window) -> Bounds<Pixels> {
        let (room, wanted) = (room(browser_window), params.window_bounds.get_bounds());
        let size = size(wanted.size.width.min(room.size.width), wanted.size.height.min(room.size.height));
        let left = wanted.left().min(room.right() - size.width).max(room.left());
        let top = wanted.top().min(room.bottom() - size.height).max(room.top());
        self.fits(Bounds::new(point(left, top), size), room)
    }

    fn put(&self, bounds: Bounds<Pixels>) {
        for (property, length) in [
            ("left", bounds.left()),
            ("top", bounds.top()),
            ("width", bounds.size.width),
            ("height", bounds.size.height),
        ] {
            self.set(property, &format!("{}px", f32::from(length)));
        }
    }

    pub(crate) fn remove(&self) {
        self.element.remove();
    }
}

/// The part of the page that people see. Safari leaves the page as it is when it opens a keyboard on the screen, and says
/// what is left above it.
fn room(browser_window: &web_sys::Window) -> Bounds<Pixels> {
    let length = |length: f64| px(length as f32);
    // Whoever has zoomed in sees a part of the page too, and it still has all of its room.
    if let Some(seen) = browser_window.visual_viewport().filter(|seen| (seen.scale() - 1.).abs() < 0.001) {
        let start = point(length(seen.offset_left()), length(seen.offset_top()));
        return Bounds::new(start, size(length(seen.width()), length(seen.height())));
    }
    let of_page = |side: Result<JsValue, JsValue>| length(side.ok().and_then(|side| side.as_f64()).unwrap_or_default());
    Bounds::new(Point::default(), size(of_page(browser_window.inner_width()), of_page(browser_window.inner_height())))
}

/// The same window, but with enough of it in the page.
fn in_reach(bounds: Bounds<Pixels>, room: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = bounds.left().min(room.right() - IN_REACH).max(room.left() + IN_REACH - bounds.size.width);
    let top = bounds.top().min(room.bottom() - IN_REACH).max(room.top());
    Bounds::new(point(left, top), bounds.size)
}

/// Which edges somebody pulls, as -1, 0 or 1 for left and right, and for top and bottom.
fn sides(edge: ResizeEdge) -> (i8, i8) {
    match edge {
        ResizeEdge::Top => (0, -1),
        ResizeEdge::TopRight => (1, -1),
        ResizeEdge::Right => (1, 0),
        ResizeEdge::BottomRight => (1, 1),
        ResizeEdge::Bottom => (0, 1),
        ResizeEdge::BottomLeft => (-1, 1),
        ResizeEdge::Left => (-1, 0),
        ResizeEdge::TopLeft => (-1, -1),
    }
}

/// The start and the length of a window in one direction, after one of its ends was pulled by `by`.
fn pulled(start: Pixels, length: Pixels, side: i8, by: Pixels, least: Pixels) -> (Pixels, Pixels) {
    match side {
        0 => (start, length),
        1 => (start, (length + by).max(least)),
        _ => {
            let new = (length - by).max(least);
            (start + length - new, new)
        }
    }
}

impl WebWindowInner {
    pub(crate) fn is_in_front(&self) -> bool {
        self.stack.active() == Some(self.handle)
    }

    /// Gets the keys, without the window hearing that it lost them for an instant.
    fn take_keys(&self) {
        self.suppress_focus_status_events.set(true);
        self.ime_mirror.focus();
        self.suppress_focus_status_events.set(false);
    }

    /// Moves a box, and the window hears of it. Not while the app does something with the window.
    fn move_to(&self, bounds: Bounds<Pixels>) {
        let Some(frame) = &self.frame else { return };
        frame.put(bounds);
        let was = std::mem::replace(&mut self.state.borrow_mut().bounds.origin, bounds.origin);
        if was != bounds.origin {
            self.with_callback(|callbacks| &mut callbacks.moved, |callback| callback());
        }
    }

    fn room(&self) -> Bounds<Pixels> {
        room(&self.browser_window)
    }

    /// Somebody takes the window where the pointer is.
    pub(crate) fn hold(&self) {
        if let Some(frame) = &self.frame
            && self.pressed_button.get().is_some()
            && !frame.is_maximized()
        {
            frame.held_at.set(Some(self.state.borrow().mouse_position));
        }
    }

    pub(crate) fn let_go(&self) {
        if let Some(frame) = &self.frame {
            frame.held_at.set(None);
        }
    }

    /// Moves the window with the pointer, which is at `pointer` in the page. Says whether somebody holds it.
    pub(crate) fn follows(&self, pointer: Point<Pixels>) -> bool {
        let Some(held_at) = self.frame.as_ref().and_then(|frame| frame.held_at.get()) else { return false };
        let size = self.state.borrow().bounds.size;
        if let Some(frame) = &self.frame {
            frame.pushed_from.set(None);
        }
        self.move_to(in_reach(Bounds::new(pointer - held_at, size), self.room()));
        true
    }

    /// The page has another size.
    pub(crate) fn fit_into_page(&self) {
        let Some(frame) = &self.frame else { return };
        let bounds = self.state.borrow().bounds;
        let fits = frame.fits(bounds, self.room());
        if fits != bounds {
            self.move_to(fits);
        }
    }

    /// Keeps what somebody types above the keyboard on the screen. A window that fills the page ends at the keyboard, so
    /// what is at its bottom stays in view, such as the field of a chat. A field further up on a long page can still be
    /// below that, and then the whole window goes up as far as it has to.
    pub(crate) fn keep_caret_in_view(self: &Rc<Self>) {
        if !self.touch_input || self.frame.as_ref().is_none_or(|frame| frame.has_room()) {
            return;
        }
        // The app can't be asked while it does something with the window.
        let this = self.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let room = this.room();
            let caret = this
                .with_input_handler(|handler| handler.ime_candidate_bounds())
                .flatten()
                .filter(|_| this.ime_mirror.virtual_keyboard_enabled());
            let covered = caret.map_or(px(0.), |caret| caret.bottom() + AROUND_CARET - room.size.height).max(px(0.));
            let start = point(room.left(), room.top() - covered);
            let bounds = Bounds::new(start, size(room.size.width, room.size.height + covered));
            if this.state.borrow().bounds != bounds {
                this.move_to(bounds);
            }
        });
    }

    /// Fills the page, or goes back to where it was. The window only hears it afterwards.
    pub(crate) fn maximize(self: &Rc<Self>) {
        let Some(frame) = self.frame.as_ref().filter(|frame| frame.has_room()) else { return };
        let bounds = self.state.borrow().bounds;
        let next = match frame.before.take() {
            Some(before) => before,
            None => {
                frame.before.set(Some(bounds));
                self.room()
            }
        };
        frame.mark("data-maximized", frame.is_maximized());
        let this = self.clone();
        wasm_bindgen_futures::spawn_local(async move { this.move_to(next) });
    }

    /// Another size, for a window that has a box.
    pub(crate) fn resize_frame(&self, size: Size<Pixels>) -> bool {
        let Some(frame) = &self.frame else { return false };
        frame.put(Bounds::new(self.state.borrow().bounds.origin, size));
        true
    }

    pub(crate) fn put_frame(&self) {
        if let Some(frame) = &self.frame {
            frame.put(self.state.borrow().bounds);
        }
    }

    /// Lets people resize the window at its edges.
    pub(crate) fn register_edges(self: &Rc<Self>) -> Vec<EventListenerHandle> {
        let Some(frame) = self.frame.as_ref().filter(|frame| frame.is_resizable) else { return Vec::new() };
        let edges = [
            (ResizeEdge::Top, "ns-resize"),
            (ResizeEdge::Right, "ew-resize"),
            (ResizeEdge::Bottom, "ns-resize"),
            (ResizeEdge::Left, "ew-resize"),
            // The corners lie above the edges.
            (ResizeEdge::TopRight, "nesw-resize"),
            (ResizeEdge::BottomRight, "nwse-resize"),
            (ResizeEdge::BottomLeft, "nesw-resize"),
            (ResizeEdge::TopLeft, "nwse-resize"),
        ];
        let Some(document) = self.browser_window.document() else { return Vec::new() };
        edges
            .into_iter()
            .filter_map(|(edge, cursor)| {
                let taken: web_sys::HtmlElement = document.create_element("div").ok()?.unchecked_into();
                let (x, y) = sides(edge);
                let (wide, near) = (format!("{}px", EDGE * 2.), format!("{}px", -EDGE));
                let place = |side: i8, from: &'static str, to: &'static str| match side {
                    0 => vec![(from, "0".to_owned()), (to, "0".to_owned())],
                    side => vec![(if side < 0 { from } else { to }, near.clone())],
                };
                let mut style = vec![("position", "absolute".to_owned()), ("cursor", cursor.to_owned())];
                style.push(("touch-action", "none".to_owned()));
                style.extend(place(x, "left", "right"));
                style.extend(place(y, "top", "bottom"));
                style.extend((x != 0).then(|| ("width", wide.clone())));
                style.extend((y != 0).then(|| ("height", wide.clone())));
                for (property, value) in style {
                    taken.style().set_property(property, &value).ok()?;
                }
                frame.element.append_child(&taken).ok()?;
                Some(self.register_edge(edge, taken))
            })
            .flatten()
            .collect()
    }

    fn register_edge(self: &Rc<Self>, edge: ResizeEdge, taken: web_sys::HtmlElement) -> [EventListenerHandle; 4] {
        type From = Rc<Cell<Option<(Point<Pixels>, Bounds<Pixels>)>>>;
        let from: From = Rc::default();
        let pointer = |event: &web_sys::PointerEvent| point(px(event.client_x() as f32), px(event.client_y() as f32));
        let takes = {
            let (this, from, taken) = (self.clone(), from.clone(), taken.clone());
            move |event: JsValue| {
                let event: web_sys::PointerEvent = event.unchecked_into();
                event.prevent_default();
                this.stack.activate(this.handle);
                if this.stack.waits_for(this.handle).is_none() && taken.set_pointer_capture(event.pointer_id()).is_ok() {
                    from.set(Some((pointer(&event), this.state.borrow().bounds)));
                }
            }
        };
        let pulls = {
            let (this, from) = (self.clone(), from.clone());
            move |event: JsValue| {
                let (Some((start, was)), Some(frame)) = (from.get(), &this.frame) else { return };
                let by = pointer(&event.unchecked_into()) - start;
                let (x, y) = sides(edge);
                let (left, width) = pulled(was.left(), was.size.width, x, by.x, frame.smallest.width);
                let (top, height) = pulled(was.top(), was.size.height, y, by.y, frame.smallest.height);
                this.move_to(Bounds::new(point(left, top), size(width, height)));
            }
        };
        let leaves = |from: From| move |_: JsValue| from.set(None);
        let target: &web_sys::EventTarget = taken.as_ref();
        [
            EventListenerHandle::add(target, "pointerdown", takes),
            EventListenerHandle::add(target, "pointermove", pulls),
            EventListenerHandle::add(target, "pointerup", leaves(from.clone())),
            EventListenerHandle::add(target, "pointercancel", leaves(from)),
        ]
    }
}

/// Gives back what a canvas draws with. A browser only has a few of these in WebGL, and takes the oldest away when there
/// are too many, which is the one of the page.
pub(crate) fn give_back(canvas: &web_sys::HtmlCanvasElement) {
    let Ok(Some(context)) = canvas.get_context("webgl2") else { return };
    let call = |on: &JsValue, name: &str, with: &[JsValue]| {
        let function: js_sys::Function = js_sys::Reflect::get(on, &name.into())?.dyn_into()?;
        js_sys::Reflect::apply(&function, on, &with.iter().collect())
    };
    let lost = call(&context, "getExtension", &["WEBGL_lose_context".into()])
        .and_then(|extension| call(&extension, "loseContext", &[]));
    if let Err(error) = lost {
        log::warn!("a closed window still has its graphics: {error:?}");
    }
}
