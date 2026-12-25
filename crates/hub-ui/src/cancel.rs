//! Escape does the same as the "Cancel" that is in front of somebody.
use std::rc::Rc;

use gpui_kit::gpui::{App, ClickEvent, ElementId, Global, WeakEntity, Window, WindowId};

use crate::button::OnClick;

/// The "Cancel" of something. Nothing happens while it can't be clicked.
pub(crate) struct Cancel(Option<OnClick>);

/// Every "Cancel" that is shown somewhere, the newest last.
#[derive(Default)]
struct Shown(Vec<(WindowId, WeakEntity<Cancel>)>);

impl Global for Shown {}

/// Keeps what a click on this button does for Escape, as long as the button is shown.
pub(crate) fn hears_escape(id: &ElementId, act: Option<OnClick>, window: &mut Window, cx: &mut App) {
    let here = window.window_handle().window_id();
    let known = window.use_keyed_state((id.clone(), "cancel"), cx, |_, cx| {
        let this = cx.weak_entity();
        cx.default_global::<Shown>().0.push((here, this));
        Cancel(None)
    });
    known.update(cx, |known, _| known.0 = act);
}

/// Does what the newest "Cancel" in this window does. Says whether there is one.
///
/// Call this once nothing else has a use for Escape, such as an open menu.
pub fn cancel(window: &mut Window, cx: &mut App) -> bool {
    let here = window.window_handle().window_id();
    let shown = &mut cx.default_global::<Shown>().0;
    shown.retain(|(_, cancel)| cancel.is_upgradable());
    let newest = shown.iter().rev().find(|(of, _)| *of == here).and_then(|(_, cancel)| cancel.upgrade());
    let Some(newest) = newest else { return false };
    if let Some(act) = newest.read(cx).0.as_ref().map(Rc::clone) {
        act(&ClickEvent::default(), window, cx);
    }
    true
}
