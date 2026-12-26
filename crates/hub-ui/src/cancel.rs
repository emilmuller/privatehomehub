//! Escape does the same as the "Cancel" that is in front of somebody, and going back in a browser or on a phone the same
//! as the arrow back.
use std::rc::Rc;

use gpui_kit::gpui::{App, ClickEvent, ElementId, Global, WeakEntity, Window, WindowId};

use crate::button::OnClick;

/// Which way a button leads out of something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Out {
    Cancel,
    Back,
}

/// What a click on such a button does. Nothing happens while it can't be clicked.
pub(crate) struct Leaves(Option<OnClick>);

/// Every one that is shown somewhere, the newest last.
#[derive(Default)]
struct Shown(Vec<(WindowId, Out, WeakEntity<Leaves>)>);

impl Global for Shown {}

/// Keeps what a click on this button does, for [`cancel`] and [`go_back`], as long as the button is shown.
pub(crate) fn leads_out(out: Out, id: &ElementId, act: Option<OnClick>, window: &mut Window, cx: &mut App) {
    let here = window.window_handle().window_id();
    let known = window.use_keyed_state((id.clone(), "out"), cx, |_, cx| {
        let this = cx.weak_entity();
        cx.default_global::<Shown>().0.push((here, out, this));
        Leaves(None)
    });
    known.update(cx, |known, _| known.0 = act);
}

/// Does what the newest "Cancel" in this window does. Says whether there is one.
///
/// Call this once nothing else has a use for Escape, such as an open menu.
pub fn cancel(window: &mut Window, cx: &mut App) -> bool {
    leave(|out| out == Out::Cancel, window, cx)
}

/// Goes back one step in this window, as the arrow or the "Cancel" in it does. Says whether there is one.
pub fn go_back(window: &mut Window, cx: &mut App) -> bool {
    leave(|_| true, window, cx)
}

fn leave(by: impl Fn(Out) -> bool, window: &mut Window, cx: &mut App) -> bool {
    let here = window.window_handle().window_id();
    let shown = &mut cx.default_global::<Shown>().0;
    shown.retain(|(_, _, leaves)| leaves.is_upgradable());
    let newest = shown.iter().rev().find(|(of, out, _)| *of == here && by(*out));
    let Some(newest) = newest.and_then(|(_, _, leaves)| leaves.upgrade()) else { return false };
    if let Some(act) = newest.read(cx).0.as_ref().map(Rc::clone) {
        act(&ClickEvent::default(), window, cx);
    }
    true
}
