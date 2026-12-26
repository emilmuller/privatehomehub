use std::{
    convert::Infallible,
    fmt::{self, Display, Formatter},
    future::{Ready, ready},
    io,
    time::Duration,
};

use n0_future::{task, time};
use send_wrapper::SendWrapper;

pub type JoinHandle<T> = SendWrapper<task::JoinHandle<T>>;

pub type Here<T> = SendWrapper<T>;

/// For what waits for something of the browser itself. A page has only one thread, so it is always the right one.
pub fn here<T>(waits: T) -> Here<T> {
    SendWrapper::new(waits)
}

pub fn spawn<T: 'static>(task: impl Future<Output = T> + 'static) -> JoinHandle<T> {
    here(task::spawn(task))
}

/// What came of work on a thread that broke, of which there are none.
#[derive(Debug)]
pub struct JoinError(Infallible);

impl Display for JoinError {
    fn fmt(&self, _: &mut Formatter<'_>) -> fmt::Result {
        match self.0 {}
    }
}

impl std::error::Error for JoinError {}

impl From<JoinError> for io::Error {
    fn from(error: JoinError) -> Self {
        match error.0 {}
    }
}

/// There is no other thread that could do it, so this does it at once.
pub fn spawn_blocking<T>(work: impl FnOnce() -> T) -> Ready<Result<T, JoinError>> {
    ready(Ok(work()))
}

pub fn sleep(duration: Duration) -> SendWrapper<time::Sleep> {
    here(time::sleep(duration))
}

pub fn timeout<F: Future>(duration: Duration, waits: F) -> SendWrapper<time::Timeout<F>> {
    here(time::timeout(duration, waits))
}

/// Starts tasks from a place that has none of its own. In a page, all places are the same.
#[derive(Clone, Debug)]
pub struct Handle;

impl Handle {
    pub fn spawn<T: 'static>(&self, task: impl Future<Output = T> + 'static) -> JoinHandle<T> {
        spawn(task)
    }

    pub fn enter(&self) -> Self {
        self.clone()
    }
}
