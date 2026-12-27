//! Time and tasks for everything that also runs in a browser.
//!
//! Everywhere else this is tokio and nothing more. A page has no tokio and only one thread, and what it waits with
//! belongs to that thread. Here it can go everywhere nevertheless, so that nobody who uses this has to know where they
//! are.

#[cfg(target_family = "wasm")]
mod browser;

#[cfg(target_family = "wasm")]
pub use browser::{Handle, Here, JoinHandle, here, sleep, spawn, spawn_blocking, timeout};
#[cfg(not(target_family = "wasm"))]
pub use tokio::{
    runtime::Handle,
    spawn,
    task::{JoinHandle, spawn_blocking},
    time::{sleep, timeout},
};
pub use web_time::{Instant, SystemTime};

/// A task that ends when nobody needs it any more.
pub struct Running(JoinHandle<()>);

impl Running {
    #[cfg(not(target_family = "wasm"))]
    pub fn new(task: impl Future<Output = ()> + Send + 'static) -> Self {
        Self(spawn(task))
    }

    #[cfg(target_family = "wasm")]
    pub fn new(task: impl Future<Output = ()> + 'static) -> Self {
        Self(spawn(task))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}
