use std::sync::Arc;

use hub_tasks::{Here, here};
use tokio::sync::Notify;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::Window;

/// Browsers do not say which networks they are in, only when they are in one again.
pub struct Online {
    rings: Arc<Notify>,
    heard: Here<(Window, Closure<dyn FnMut()>)>,
}

impl Online {
    pub fn watch() -> Option<Self> {
        let window = web_sys::window()?;
        let rings = Arc::new(Notify::new());
        let ring = rings.clone();
        let heard = Closure::<dyn FnMut()>::new(move || ring.notify_one());
        window.add_event_listener_with_callback("online", heard.as_ref().unchecked_ref()).ok()?;
        Some(Self { rings, heard: here((window, heard)) })
    }

    pub async fn again(&mut self) {
        self.rings.notified().await;
    }
}

impl Drop for Online {
    fn drop(&mut self) {
        let (window, heard) = &*self.heard;
        _ = window.remove_event_listener_with_callback("online", heard.as_ref().unchecked_ref());
    }
}
