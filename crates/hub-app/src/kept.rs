use std::{
    any::{Any, TypeId},
    collections::HashMap,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global};

use crate::Badges;

/// What stays for as long as somebody is signed in, although they go to other places in the app.
#[derive(Default)]
pub struct Kept(HashMap<TypeId, Box<dyn Any>>);

impl Global for Kept {}

/// The one of this kind, which is made when it is not there yet.
pub fn keep<T: 'static>(cx: &mut App, make: impl FnOnce(&mut Context<T>) -> T) -> Entity<T> {
    let kind = TypeId::of::<T>();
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
