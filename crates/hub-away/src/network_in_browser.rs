use std::sync::Arc;

use tokio::sync::Notify;
use wasm_bindgen::{JsCast, closure::Closure};

use crate::{AwayError, Result};

/// Browsers do not say which networks they are in, only when they are in one again.
pub struct Network {
    online: Arc<Notify>,
    heard: Closure<dyn FnMut()>,
}

impl Network {
    pub async fn watch() -> Result<Self> {
        let online = Arc::new(Notify::new());
        let rings = online.clone();
        let heard = Closure::<dyn FnMut()>::new(move || rings.notify_one());
        window()?
            .add_event_listener_with_callback("online", heard.as_ref().unchecked_ref())
            .map_err(|error| AwayError::Setup(format!("{error:?}")))?;
        Ok(Self { online, heard })
    }

    pub async fn changed(&mut self) -> Result<()> {
        self.online.notified().await;
        Ok(())
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        if let Ok(window) = window() {
            _ = window.remove_event_listener_with_callback("online", self.heard.as_ref().unchecked_ref());
        }
    }
}

fn window() -> Result<web_sys::Window> {
    web_sys::window().ok_or_else(|| AwayError::setup("there is no page"))
}
