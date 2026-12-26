use std::sync::{Arc, OnceLock};

use futures::stream::BoxStream;

use crate::nearby::Sighting;

/// What only the app itself can find out on a phone or in a browser. On a computer this crate asks the system, and nobody
/// has to say anything.
#[derive(Clone)]
pub struct Phone {
    /// What people call it, such as `Alice's iPhone`. The list of devices shows it.
    pub name: String,
    /// Begins to look for services named [`NEARBY`](hub_protocol::NEARBY) on this network, and goes on for as long as
    /// somebody reads the stream.
    pub looks_around: Arc<dyn Fn() -> BoxStream<'static, Sighting> + Send + Sync>,
}

static PHONE: OnceLock<Phone> = OnceLock::new();

impl Phone {
    /// Belongs at the very start of the app, and of everything that runs without it, such as what shows notifications.
    /// Only the first time counts.
    pub fn is_this(self) {
        let _ = PHONE.set(self);
    }

    pub(crate) fn this() -> Option<&'static Self> {
        PHONE.get()
    }
}

/// What this device is called.
pub(crate) fn device_name() -> String {
    #[cfg(not(target_family = "wasm"))]
    let name = gethostname::gethostname().into_string().ok().filter(|name| !name.is_empty());
    #[cfg(target_family = "wasm")]
    let name = None;
    Phone::this().map(|phone| phone.name.clone()).or(name).unwrap_or("Computer".into())
}
