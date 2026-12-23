use std::{
    any::{Any, TypeId},
    collections::HashMap,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global, Window, WindowId};

use crate::Badges;

/// What stays for as long as somebody is signed in, although they go to other places in the app.
#[derive(Default)]
pub struct Kept(HashMap<(Option<WindowId>, TypeId), Box<dyn Any>>);

impl Global for Kept {}

/// The one of this kind, which is made when it is not there yet. All windows share it, so it is for what the app knows
/// and does. What people look at belongs in [`keep_in`].
pub fn keep<T: 'static>(cx: &mut App, make: impl FnOnce(&mut Context<T>) -> T) -> Entity<T> {
    keep_for(None, cx, make)
}

/// The one of this kind in a window, for as long as the window is open: a page that is still as somebody left it, while
/// another window shows another one.
pub fn keep_in<T: 'static>(
    window: &mut Window,
    cx: &mut App,
    make: impl FnOnce(&mut Window, &mut Context<T>) -> T,
) -> Entity<T> {
    keep_for(Some(window.window_handle().window_id()), cx, |cx| make(window, cx))
}

/// Lets go of what belonged to a window.
pub(crate) fn window_closed(window: WindowId, cx: &mut App) {
    let kept = &mut cx.default_global::<Kept>().0;
    let gone: Vec<_> = kept.extract_if(|(place, _), _| *place == Some(window)).collect();
    drop(gone);
}

fn keep_for<T: 'static>(
    window: Option<WindowId>,
    cx: &mut App,
    make: impl FnOnce(&mut Context<T>) -> T,
) -> Entity<T> {
    let kind = (window, TypeId::of::<T>());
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
}
