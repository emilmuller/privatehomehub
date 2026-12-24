use std::{
    future::{Future, pending},
    pin::pin,
    time::Duration,
};

use futures::{Stream, StreamExt};
use gpui_kit::{App, Context, Global, Task};
use tokio::{
    runtime::{Builder, Handle, Runtime},
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
};

/// How long the app waits at its end for what is being written or looked up. Windows can take many seconds to find out
/// that a computer is not there, and nobody wants to wait for that any more.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// The runtime that talks to the network. The user interface has its own and must never wait for this one.
pub struct Online {
    handle: Handle,
    /// Only gone while the app ends.
    runtime: Option<Runtime>,
}

impl Global for Online {}

impl Drop for Online {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(LAST_WORDS);
        }
    }
}

impl Online {
    pub(crate) fn start() -> Self {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("online")
            .enable_all()
            .build()
            .expect("a computer that can open windows can start two threads");
        Self { handle: runtime.handle().clone(), runtime: Some(runtime) }
    }

    /// For parts that have threads of their own and speak to the hub from there.
    pub fn handle(cx: &App) -> Handle {
        cx.global::<Self>().handle.clone()
    }
}

/// For what brings threads of its own and talks to the hub from there.
pub fn runtime(cx: &App) -> Handle {
    cx.global::<Online>().handle.clone()
}

/// Runs a call to the hub. Await the task on the user interface side, or detach it.
pub fn online<T: Send + 'static>(cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
    let call = cx.global::<Online>().handle.spawn(call);
    cx.background_executor().spawn(async move {
        match call.await {
            Ok(answer) => answer,
            // The app is about to be gone.
            Err(error) if error.is_cancelled() => pending().await,
            // A bug inside of the call.
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    })
}

/// Reads a stream of events from the hub, for as long as somebody holds the receiver. It ends when the stream does.
pub fn follow<T: Send + 'static>(cx: &App, events: impl Stream<Item = T> + Send + 'static) -> UnboundedReceiver<T> {
    let (sender, receiver) = unbounded_channel();
    cx.global::<Online>().handle.spawn(async move {
        let mut events = pin!(events);
        loop {
            let event = tokio::select! {
                event = events.next() => event,
                () = sender.closed() => return,
            };
            let Some(event) = event else { return };
            if sender.send(event).is_err() {
                return;
            }
        }
    });
    receiver
}

/// Lets a task run for as long as the view is there, and no longer.
///
/// A detached one that waits for the next event only notices with that event that the view is gone. Until then it holds
/// on to what it uses, such as a file that somebody needs when they sign in again.
pub fn run_with<V: 'static, T: 'static>(task: Task<T>, cx: &mut Context<V>) {
    cx.on_release(move |_, _| drop(task)).detach();
}
