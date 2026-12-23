//! Work that goes on while the phone shows something else.

use std::{future::Future, sync::LazyLock};

use tokio::{
    runtime::{Builder, Runtime},
    task::JoinHandle,
};

use crate::{Result, Trouble};

/// Two threads are plenty: the phone only waits and decrypts.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    let mut builder = Builder::new_multi_thread();
    builder.worker_threads(2).thread_name("hub").enable_all().build().expect("a phone that can start threads")
});

/// Ends its work when it is dropped.
pub(crate) struct Work(JoinHandle<()>);

impl Work {
    /// For something short that ends by itself.
    pub fn detach(self) {
        std::mem::forget(self);
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn go_on(work: impl Future<Output = ()> + Send + 'static) -> Work {
    Work(RUNTIME.spawn(work))
}

/// Does something for the app, which waits for it. If the app stops waiting, so does this.
pub(crate) async fn run<T: Send + 'static>(work: impl Future<Output = Result<T>> + Send + 'static) -> Result<T> {
    struct Waiting<T>(JoinHandle<T>);
    impl<T> Drop for Waiting<T> {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let mut waiting = Waiting(RUNTIME.spawn(work));
    (&mut waiting.0).await.unwrap_or(Err(Trouble::Broken))
}

/// Follows something until the app lets go of it.
#[derive(uniffi::Object)]
pub struct Watch(#[allow(dead_code, reason = "it works by being dropped")] Work);

impl Watch {
    pub(crate) fn over(work: impl Future<Output = ()> + Send + 'static) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self(go_on(work)))
    }
}
