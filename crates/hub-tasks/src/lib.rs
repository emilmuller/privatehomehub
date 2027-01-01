//! Time and tasks for everything that also runs in a browser.
//!
//! Everywhere else this is tokio and nothing more. A page has no tokio and only one thread, and what it waits with
//! belongs to that thread. Here it can go everywhere nevertheless, so that nobody who uses this has to know where they
//! are.

#[cfg(not(target_family = "wasm"))]
mod background;
#[cfg(target_family = "wasm")]
mod browser;

#[cfg(not(target_family = "wasm"))]
pub use background::{comes_last, in_background};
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

/// Waits here, on a thread that is not one of the runtime's, for what needs the runtime. `None` if the runtime ends
/// before that: nothing more comes then, and whoever still waits for a time to pass would panic.
#[cfg(not(target_family = "wasm"))]
pub fn wait_here<T>(runtime: &Handle, what: impl Future<Output = T>) -> Option<T> {
    use std::{future::poll_fn, pin::pin, task::Poll};

    // The runtime takes its tasks away first, and then the time.
    let mut ending = Running(runtime.spawn(std::future::pending()));
    let mut what = pin!(what);
    runtime.block_on(poll_fn(|cx| match pin!(&mut ending.0).poll(cx) {
        Poll::Ready(_) => Poll::Ready(None),
        Poll::Pending => what.as_mut().poll(cx).map(Some),
    }))
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_thread_that_waits_ends_with_the_runtime() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let handle = runtime.handle().clone();
        assert_eq!(wait_here(&handle, async { 7 }), Some(7));
        let wait = |_| {
            let handle = handle.clone();
            std::thread::spawn(move || {
                wait_here(&handle, async {
                    loop {
                        sleep(Duration::from_millis(1)).await;
                    }
                })
            })
        };
        let waiting: Vec<std::thread::JoinHandle<Option<()>>> = (0..20).map(wait).collect();
        std::thread::sleep(Duration::from_millis(50));
        runtime.shutdown_timeout(Duration::from_millis(500));
        for thread in waiting {
            assert_eq!(thread.join().expect("no panic"), None);
        }
    }
}
