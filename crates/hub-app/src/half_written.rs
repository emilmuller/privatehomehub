//! What people have begun to write. It waits for them when they close a window, look at something else, or come back
//! after the app has locked. It is only in memory, because a computer that people share keeps nothing they can read.

use std::collections::HashMap;

use gpui_kit::{App, Global, SharedString};
use uuid::Uuid;

use crate::Account;

#[derive(Default)]
struct HalfWritten(HashMap<(Uuid, SharedString), SharedString>);

impl Global for HalfWritten {}

/// Remembers what is in a field that belongs to `place`, such as a chat. Nothing in it means that it was sent.
pub fn keep_half_written(place: impl Into<SharedString>, text: SharedString, cx: &mut App) {
    if !Account::is_in(cx) {
        return;
    }
    let place = (cx.global::<Account>().me.user_id, place.into());
    let all = &mut cx.default_global::<HalfWritten>().0;
    if text.trim().is_empty() {
        all.remove(&place);
    } else {
        all.insert(place, text);
    }
}

/// What the person who is in has begun to write there.
pub fn half_written(place: impl Into<SharedString>, cx: &App) -> Option<SharedString> {
    let me = cx.global::<Account>().me.user_id;
    cx.try_global::<HalfWritten>()?.0.get(&(me, place.into())).cloned()
}
