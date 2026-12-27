//! What a home has changed about a page, for everything that is drawn as a part of it: the page is called something else,
//! and there is something beside it. The page itself does not know.
//!
//! A window knows what is changed about the page that it shows, see [`set_arranged`]. The parts of the page ask their
//! window, because each of them can be drawn again without what is around it.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, Context, Entity, Global, Pixels, SharedString, Window, WindowId, div, px};

use crate::{
    Edge, Scrolls,
    frame::{on_page, whole_page_width},
    side, side_width,
    style::wide,
};

/// With less room than this for both, what is beside a page is under it.
const BOTH: f32 = 860.;
const BESIDE: &str = "beside";
const WIDTH: f32 = 300.;

/// How a home wants a page.
pub struct Arranged {
    /// What the page calls itself.
    usual: SharedString,
    name: SharedString,
    beside: Option<AnyView>,
}

impl Arranged {
    pub fn new(usual: impl Into<SharedString>) -> Self {
        let usual = usual.into();
        Self { name: usual.clone(), usual, beside: None }
    }

    /// The page that calls itself `usual` is called `name` from now on, with something beside it under its title.
    pub fn change(&mut self, usual: SharedString, name: SharedString, beside: Option<AnyView>, cx: &mut Context<Self>) {
        if self.usual != usual || self.name != name || self.beside != beside {
            (self.usual, self.name, self.beside) = (usual, name, beside);
            cx.notify();
        }
    }
}

/// The page that each window shows.
#[derive(Default)]
struct Shown(HashMap<WindowId, Entity<Arranged>>);

impl Global for Shown {}

/// Says what is changed about the page that a window shows now.
pub fn set_arranged(page: Option<Entity<Arranged>>, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if here(window, cx) == page.as_ref() {
        return;
    }
    let shown = &mut cx.default_global::<Shown>().0;
    match page {
        Some(page) => shown.insert(id, page),
        None => shown.remove(&id),
    };
}

pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Shown>().0.remove(&window);
}

fn here<'a>(window: &Window, cx: &'a App) -> Option<&'a Entity<Arranged>> {
    cx.try_global::<Shown>()?.0.get(&window.window_handle().window_id())
}

/// What a title says here.
pub(crate) fn called_here(title: SharedString, window: &Window, cx: &App) -> SharedString {
    match here(window, cx).map(|page| page.read(cx)) {
        Some(page) if page.usual == title => page.name.clone(),
        _ => title,
    }
}

/// Whether a title only says which page this is, and nothing about what is on it.
pub(crate) fn is_its_name(title: &SharedString, window: &Window, cx: &App) -> bool {
    here(window, cx).is_some_and(|page| page.read(cx).name == *title)
}

fn beside(window: &Window, cx: &App) -> Option<AnyView> {
    here(window, cx)?.read(cx).beside.clone()
}

/// What it takes from the width of the page.
pub(crate) fn width_beside(whole: Pixels, window: &Window, cx: &App) -> Pixels {
    let is_beside = whole >= wide(BOTH) && beside(window, cx).is_some();
    if is_beside { px(side_width(BESIDE, WIDTH, cx)) } else { px(0.) }
}

/// The body of a page with what is beside it.
#[derive(IntoElement)]
pub(crate) struct WithBeside(pub AnyElement);

impl RenderOnce for WithBeside {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(beside) = beside(window, cx) else { return self.0 };
        let is_wide = whole_page_width(window, cx) >= wide(BOTH);
        let content = div().id("beside-page").scrolls().p(px(16.)).child(beside);
        let body = div().flex().flex_1().min_w_0().min_h_0().child(self.0);
        let both = div().flex().size_full();
        if is_wide {
            let beside = side(BESIDE, Edge::Right, WIDTH, content.size_full(), cx);
            return both.child(body).child(beside).into_any_element();
        }
        let most = window.viewport_size().height * 0.4;
        both.flex_col()
            .child(body.w_full())
            .child(div().flex_none().w_full().h(most).child(on_page(content.size_full())))
            .into_any_element()
    }
}
