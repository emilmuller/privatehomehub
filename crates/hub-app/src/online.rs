use std::{future::Future, pin::pin};

use futures::{Stream, StreamExt};
use gpui_kit::{App, Global, Task};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
};

/// The runtime that talks to the network. The user interface has its own and must never wait for this one.
pub struct Online(tokio::runtime::Runtime);

impl Global for Online {}

impl Online {
    pub(crate) fn start() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("online")
            .enable_all()
            .build()
            .expect("a computer that can open windows can start two threads");
        Self(runtime)
    }

    /// For parts that have threads of their own and speak to the hub from there.
    pub fn handle(cx: &App) -> tokio::runtime::Handle {
        cx.global::<Self>().0.handle().clone()
    }
}

/// For what brings threads of its own and talks to the hub from there.
pub fn runtime(cx: &App) -> Handle {
    cx.global::<Online>().0.handle().clone()
}

/// Runs a call to the hub. Await the task on the user interface side, or detach it.
pub fn online<T: Send + 'static>(cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
    let call = cx.global::<Online>().0.spawn(call);
    cx.background_executor().spawn(async move {
        match call.await {
            Ok(answer) => answer,
            // Nothing cancels these calls, so the only way here is a bug inside one.
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    })
}

/// Reads a stream of events from the hub, for as long as somebody holds the receiver. It ends when the stream does.
pub fn follow<T: Send + 'static>(cx: &App, events: impl Stream<Item = T> + Send + 'static) -> UnboundedReceiver<T> {
    let (sender, receiver) = unbounded_channel();
    cx.global::<Online>().0.spawn(async move {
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
