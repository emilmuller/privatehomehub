//! Keeps the screen on for as long as somebody holds this and the page can be seen. A browser does no more than that.

use std::{cell::RefCell, rc::Rc};

use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

/// What the browser gives for it. Nothing until it has answered, and an error once nobody needs it any more.
type Lock = Rc<RefCell<Result<Option<JsValue>, ()>>>;

pub struct KeepAwake(Lock);

impl KeepAwake {
    pub fn new(_why: &str, screen: bool) -> Option<Self> {
        let lock: Lock = screen.then(|| Rc::new(RefCell::new(Ok(None))))?;
        let given = lock.clone();
        spawn_local(async move {
            match ask().await {
                Ok(lock) if given.borrow().is_err() => release(&lock),
                Ok(lock) => _ = given.replace(Ok(Some(lock))),
                Err(error) => tracing::info!(?error, "the screen may turn off meanwhile"),
            }
        });
        Some(Self(lock))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        if let Ok(Some(lock)) = self.0.replace(Err(())) {
            release(&lock);
        }
    }
}

async fn ask() -> Result<JsValue, JsValue> {
    let navigator = web_sys::window().ok_or(JsValue::NULL)?.navigator();
    let wake_lock = Reflect::get(&navigator, &"wakeLock".into())?;
    let request: Function = Reflect::get(&wake_lock, &"request".into())?.dyn_into()?;
    let answer: Promise = request.call1(&wake_lock, &"screen".into())?.dyn_into()?;
    JsFuture::from(answer).await
}

fn release(lock: &JsValue) {
    let done = Reflect::get(lock, &"release".into())
        .and_then(|release| release.dyn_into::<Function>())
        .and_then(|release| release.call0(lock));
    if let Err(error) = done {
        tracing::warn!(?error, "the screen stays on");
    }
}
