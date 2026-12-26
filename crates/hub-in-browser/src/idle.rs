//! Whether anybody is still there.

use std::{cell::Cell, rc::Rc, time::Duration};

use hub_tasks::SystemTime;
use wasm_bindgen::prelude::*;
use web_sys::{AddEventListenerOptions, window};

/// All that people do on a page.
const ACTS: [&str; 5] = ["keydown", "pointerdown", "pointermove", "touchmove", "wheel"];

/// Notes when somebody did something last. It goes on counting while the computer sleeps.
pub struct Idle {
    since: Rc<Cell<SystemTime>>,
    listener: Closure<dyn Fn()>,
}

impl Idle {
    pub fn watch() -> Self {
        let since = Rc::new(Cell::new(SystemTime::now()));
        let acted = since.clone();
        let listener = Closure::<dyn Fn()>::new(move || acted.set(SystemTime::now()));
        let options = AddEventListenerOptions::new();
        options.set_capture(true);
        options.set_passive(true);
        if let Some(window) = window() {
            for act in ACTS {
                let listener = listener.as_ref().unchecked_ref();
                _ = window.add_event_listener_with_callback_and_add_event_listener_options(act, listener, &options);
            }
        }
        Self { since, listener }
    }

    pub fn time(&self) -> Duration {
        self.since.get().elapsed().unwrap_or_default()
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        let Some(window) = window() else { return };
        for act in ACTS {
            let listener = self.listener.as_ref().unchecked_ref();
            _ = window.remove_event_listener_with_callback_and_bool(act, listener, true);
        }
    }
}
