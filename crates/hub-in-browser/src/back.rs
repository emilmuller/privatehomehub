//! The Back button of the browser, and the swipe that does the same on a phone. Leaving the page signs out, so it closes
//! what is in front as long as there is something.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{AnyWindowHandle, App, Keystroke};
use hub_app::say_here;
use hub_ui::{go_back as step_back, is_menu_open};
use wasm_bindgen::prelude::*;
use web_sys::window;

/// After one of these, a browser counts a step in its history as something that the person did.
const ACTS: [&str; 2] = ["keydown", "pointerup"];

/// From now on, for as long as the page is there. `page` is the window that has all the others in it.
pub fn watch(page: AnyWindowHandle, cx: &App) {
    // Whether there is a step to go back to that is still this page.
    let has_step = Rc::new(Cell::new(false));
    let steps = has_step.clone();
    let acts = Closure::<dyn Fn()>::new(move || {
        if !steps.replace(true) {
            step();
        }
    });
    let cx = cx.to_async();
    let back = Closure::<dyn Fn()>::new(move || {
        has_step.set(false);
        cx.update(|cx| {
            if go_back(page, cx) {
                has_step.set(true);
                step();
            }
        });
    });
    if let Some(window) = window() {
        for act in ACTS {
            _ = window.add_event_listener_with_callback_and_bool(act, acts.as_ref().unchecked_ref(), true);
        }
        _ = window.add_event_listener_with_callback("popstate", back.as_ref().unchecked_ref());
    }
    acts.forget();
    back.forget();
}

fn step() {
    if let Some(history) = window().and_then(|window| window.history().ok()) {
        _ = history.push_state_with_url(&JsValue::NULL, "", None);
    }
}

/// Closes a menu, goes one step back in the window in front, or closes that. Says whether there was anything.
fn go_back(page: AnyWindowHandle, cx: &mut App) -> bool {
    let further = |cx: &App| cx.windows().into_iter().rfind(|window| *window != page);
    let front = cx.active_window().filter(|window| *window != page).or_else(|| further(cx)).unwrap_or(page);
    let escape = Keystroke { key: "escape".into(), ..Keystroke::default() };
    let closed = front.update(cx, |_, window, cx| {
        // A menu has a use for Escape, and what is below it stays until that is closed.
        let is_taken = (!is_menu_open(window, cx) && step_back(window, cx)) || window.dispatch_keystroke(escape, cx);
        if !is_taken && front != page {
            window.remove_window();
        }
        is_taken || front != page
    });
    let closed = closed.unwrap_or_default();
    if !closed {
        say_here("Go back once more to leave the page and sign out.".into(), cx);
    }
    closed
}
