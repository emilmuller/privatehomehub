use std::{
    future::{Future, pending},
    pin::pin,
    time::Duration,
};

use futures::{
    Stream, StreamExt,
    future::{Either, select},
};
use gpui_kit::{App, AsyncApp, Context, Global, SharedString, Task, Window};
use hub_client::{Error, Session};
use hub_tasks::Handle;
use hub_ui::{Coming, PATIENCE};
use tokio::sync::{
    mpsc::{UnboundedReceiver, unbounded_channel},
    watch,
};

use crate::{Account, failure};

/// How long the app waits at its end for what is being written or looked up. Windows can take many seconds to find out
/// that a computer is not there, and nobody wants to wait for that any more.
#[cfg(not(target_family = "wasm"))]
const LAST_WORDS: Duration = Duration::from_millis(500);

/// The runtime that talks to the network. The user interface has its own and must never wait for this one. A page has one
/// for everything.
pub struct Online {
    handle: Handle,
    /// Only gone while the app ends.
    #[cfg(not(target_family = "wasm"))]
    runtime: Option<tokio::runtime::Runtime>,
}

impl Global for Online {}

#[cfg(not(target_family = "wasm"))]
impl Drop for Online {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(LAST_WORDS);
        }
    }
}

impl Online {
    #[cfg(target_family = "wasm")]
    pub(crate) fn start() -> Self {
        Self { handle: Handle }
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn start() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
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

/// Runs a call to the hub. Await the task on the user interface side, or detach it. A page or a window that opens at the
/// same time waits a moment for the answer, see [`Coming`].
pub fn online<T: Send + 'static>(cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
    run(Some(Coming::new(cx)), cx, call)
}

/// The same for what nobody waits for: what they did and see done already, what they may want to see next, or whether what
/// they see is still right. A page that opens meanwhile doesn't wait for it either.
pub fn online_aside<T: Send + 'static>(cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
    run(None, cx, call)
}

fn run<T: Send + 'static>(coming: Option<Coming>, cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
    let call = cx.global::<Online>().handle.spawn(call);
    cx.spawn(async move |_| {
        let answer = call.await;
        drop(coming);
        match answer {
            Ok(answer) => answer,
            // A bug inside of the call.
            #[cfg(not(target_family = "wasm"))]
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            // The app is about to be gone.
            Err(_) => pending().await,
        }
    })
}

/// What a page does with the answer of the hub. The task ends with the page, and when it is dropped.
pub trait AskHub<V> {
    /// Runs a call to the hub like [`online`], and then `then` with the answer.
    fn ask<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
    ) -> Task<()>;

    /// The same for what needs the window as well.
    fn ask_in<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        call: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
    ) -> Task<()>;
}

impl<V: 'static> AskHub<V> for Context<'_, V> {
    fn ask<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
    ) -> Task<()> {
        let call = online(self, call);
        self.spawn(async move |this, cx| {
            let answer = call.await;
            _ = this.update(cx, |this, cx| then(this, answer, cx));
        })
    }

    fn ask_in<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        call: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
    ) -> Task<()> {
        let call = online(self, call);
        self.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            _ = this.update_in(cx, |this, window, cx| then(this, answer, window, cx));
        })
    }
}

/// Runs a last call when the app quits, for `on_app_quit`. What [`online`] gives back comes through the user interface, and
/// that stands still by then, so waiting for it would only take all the time there is.
pub fn online_at_quit<F: Future<Output = ()> + Send + 'static>(cx: &App, call: F) -> impl Future<Output = ()> + use<F> {
    let call = cx.global::<Online>().handle.spawn(call);
    async move { _ = call.await }
}

/// Waits for what a page shows before it goes there, but not for longer than anybody wants to. Then it gives the task back,
/// and the page can say itself that it's waiting.
pub async fn soon<T: Unpin + 'static>(answer: Task<T>, cx: &AsyncApp) -> Result<T, Task<T>> {
    let patience = cx.background_executor().timer(PATIENCE);
    match select(answer, pin!(patience)).await {
        Either::Left((answer, _)) => Ok(answer),
        Either::Right(((), answer)) => Err(answer),
    }
}

/// Asks the hub for something, and has words for it if that does not work.
pub fn ask_hub<T, F>(call: impl FnOnce(Session) -> F, cx: &mut App) -> Task<Result<T, SharedString>>
where
    T: Send + 'static,
    F: Future<Output = Result<T, Error>> + Send + 'static,
{
    let answer = online(cx, call(Account::session(cx)));
    cx.spawn(async move |cx| {
        let answer = answer.await;
        answer.map_err(|error| cx.update(|cx| failure(&error, cx)))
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

/// Work that takes a while: how far it is, and what came of it.
pub enum Step<P, O> {
    Now(P),
    Ended(O),
}

/// Nobody can read faster than this.
const TELL: Duration = Duration::from_millis(200);

/// Does something that takes a while, for as long as somebody holds the receiver.
pub fn follow_work<P, O>(
    cx: &App,
    mut progress: watch::Receiver<P>,
    work: impl Future<Output = O> + Send + 'static,
) -> UnboundedReceiver<Step<P, O>>
where
    P: Clone + Send + Sync + 'static,
    O: Send + 'static,
{
    let (sender, receiver) = unbounded_channel();
    cx.global::<Online>().handle.spawn(async move {
        let mut work = pin!(work);
        loop {
            tokio::select! {
                outcome = &mut work => return drop(sender.send(Step::Ended(outcome))),
                () = sender.closed() => return,
                () = hub_tasks::sleep(TELL) => {}
            }
            if progress.has_changed().unwrap_or(false) {
                let now = progress.borrow_and_update().clone();
                let _ = sender.send(Step::Now(now));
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
