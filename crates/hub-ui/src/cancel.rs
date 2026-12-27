//! Escape does the same as the "Cancel" that is in front of somebody, and going back in a browser or on a phone the same
//! as the arrow back.
use std::rc::Rc;

use gpui_kit::gpui::{App, ClickEvent, ElementId, Entity, Global, WeakEntity, Window, WindowId};

use crate::{
    button::OnClick,
    drawer::{close_list, open_under},
};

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

/// Goes back one step in this window: closes a list that hangs under its name, or does what the newest arrow or "Cancel"
/// in it does. Says whether there was anything.
///
/// A menu goes first, so ask [`is_menu_open`](crate::is_menu_open) before.
pub fn go_back(window: &mut Window, cx: &mut App) -> bool {
    if open_under(window, cx).is_some() {
        close_list(window, cx);
        return true;
    }
    leave(|_| true, window, cx)
}

/// Lets [`go_back`] do this for as long as it is drawn, for something that goes away without a button.
pub fn leads_back(
    id: impl Into<ElementId>,
    act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    leads_out(Out::Back, &id.into(), Some(Rc::new(act)), window, cx);
}

fn leave(by: impl Fn(Out) -> bool, window: &mut Window, cx: &mut App) -> bool {
    let here = window.window_handle().window_id();
    let shown = &mut cx.default_global::<Shown>().0;
    shown.retain(|(_, _, leaves)| leaves.is_upgradable());
    let here = shown.iter().rev().filter(|(of, out, _)| *of == here && by(*out));
    let here: Vec<_> = here.filter_map(|(_, out, leaves)| Some((*out, leaves.upgrade()?))).collect();
    // An arrow that is there without leading anywhere is not in the way. A "Cancel" has to wait.
    let acts = |(out, leaves): (Out, Entity<Leaves>)| {
        let act = leaves.read(cx).0.as_ref().map(Rc::clone);
        (act.is_some() || out == Out::Cancel).then_some(act)
    };
    let Some(act) = here.into_iter().find_map(acts) else { return false };
    if let Some(act) = act {
        act(&ClickEvent::default(), window, cx);
    }
    true
}
