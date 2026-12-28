use std::{
    any::{Any, TypeId},
    collections::HashMap,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global, Window, WindowId};

use crate::Badges;

/// What stays for as long as somebody is signed in, although they go to other places in the app.
#[derive(Default)]
pub struct Kept(HashMap<(Option<(WindowId, usize)>, TypeId), Box<dyn Any>>);

impl Global for Kept {}

/// Which tab is in front in each window.
#[derive(Default)]
struct Front(HashMap<WindowId, usize>);

impl Global for Front {}

pub(crate) fn set_tab(window: WindowId, tab: usize, cx: &mut App) {
    cx.default_global::<Front>().0.insert(window, tab);
}

pub(crate) fn tab(window: WindowId, cx: &App) -> usize {
    cx.try_global::<Front>().and_then(|front| front.0.get(&window).copied()).unwrap_or_default()
}

/// The one of this kind, which is made when it is not there yet. All windows share it, so it is for what the app knows
/// and does. What people look at belongs in [`keep_in`].
pub fn keep<T: 'static>(cx: &mut App, make: impl FnOnce(&mut Context<T>) -> T) -> Entity<T> {
    keep_for(None, cx, make)
}

/// The one of this kind in the tab in front in a window, for as long as the tab is open: a page that is still as somebody
/// left it, while other tabs and windows show others.
pub fn keep_in<T: 'static>(
    window: &mut Window,
    cx: &mut App,
    make: impl FnOnce(&mut Window, &mut Context<T>) -> T,
) -> Entity<T> {
    let window_id = window.window_handle().window_id();
    let tab = tab(window_id, cx);
    keep_for(Some((window_id, tab)), cx, |cx| make(window, cx))
}

/// The same as [`keep`], if it is there already.
pub fn kept<T: 'static>(cx: &App) -> Option<Entity<T>> {
    cx.try_global::<Kept>()?.0.get(&(None, TypeId::of::<T>()))?.downcast_ref::<Entity<T>>().cloned()
}

/// The same as [`keep_in`], if it is there already: the page that somebody clicked in, for what is on several of them.
pub fn kept_in<T: 'static>(window: &Window, cx: &App) -> Option<Entity<T>> {
    let window = window.window_handle().window_id();
    let place = Some((window, tab(window, cx)));
    cx.try_global::<Kept>()?.0.get(&(place, TypeId::of::<T>()))?.downcast_ref::<Entity<T>>().cloned()
}

/// All of this kind, in every window and tab.
pub fn all_kept<T: 'static>(cx: &App) -> Vec<Entity<T>> {
    let kept = cx.try_global::<Kept>().into_iter().flat_map(|kept| kept.0.values());
    kept.filter_map(|one| one.downcast_ref::<Entity<T>>().cloned()).collect()
}

/// Lets go of what belonged to a window.
pub(crate) fn window_closed(window: WindowId, cx: &mut App) {
    cx.default_global::<Front>().0.remove(&window);
    forget(|(there, _)| there == window, cx);
}

/// Lets go of what belonged to a tab.
pub(crate) fn tab_closed(window: WindowId, tab: usize, cx: &mut App) {
    forget(|place| place == (window, tab), cx);
}

fn forget(is_gone: impl Fn((WindowId, usize)) -> bool, cx: &mut App) {
    let kept = &mut cx.default_global::<Kept>().0;
    let gone: Vec<_> = kept.extract_if(|(place, _), _| place.is_some_and(&is_gone)).collect();
    drop(gone);
}

fn keep_for<T: 'static>(
    place: Option<(WindowId, usize)>,
    cx: &mut App,
    make: impl FnOnce(&mut Context<T>) -> T,
) -> Entity<T> {
    let kind = (place, TypeId::of::<T>());
    let kept = cx.default_global::<Kept>().0.get(&kind).and_then(|entity| entity.downcast_ref::<Entity<T>>()).cloned();
    kept.unwrap_or_else(|| {
        let entity = cx.new(make);
        cx.default_global::<Kept>().0.insert(kind, Box::new(entity.clone()));
        entity
    })
}

/// Lets go of everything. The app does this when somebody signs out, so that nothing of theirs is there for the next
/// one.
pub fn let_go(cx: &mut App) {
    let kept = std::mem::take(&mut cx.default_global::<Kept>().0);
    drop(kept);
    cx.set_global(Badges::default());
    crate::doing::forget(cx);
    crate::arranged::forget(cx);
}
