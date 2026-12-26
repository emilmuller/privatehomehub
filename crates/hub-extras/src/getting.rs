use std::{
    path::PathBuf,
    sync::{LazyLock, Mutex, MutexGuard, OnceLock, PoisonError},
    time::Duration,
};

use futures::{
    FutureExt,
    future::{AbortHandle, AbortRegistration, Abortable, BoxFuture, Shared, select},
};
use hub_release::{Download, unpack};
use tokio::{runtime::Handle, sync::watch};

use crate::{Extra, FOLDER, Files};

/// When to ask again for something that did not come, if nobody says that it may work now.
const LATER: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct Error(String);

/// Hears how many bytes have come.
pub type Heard = Box<dyn FnMut(u64) + Send>;

type Fetch = dyn Fn(Download, PathBuf, Heard) -> BoxFuture<'static, Result<(), String>> + Send + Sync;

struct Way {
    handle: Handle,
    fetch: Box<Fetch>,
}

static WAY: OnceLock<Way> = OnceLock::new();

/// What is being downloaded. Everybody who needs the same thing waits for the same download.
static RUNNING: Mutex<Vec<(Extra, Running)>> = Mutex::new(Vec::new());
type Running = Shared<BoxFuture<'static, Result<(), Error>>>;

static COMING: LazyLock<watch::Sender<Vec<Coming>>> = LazyLock::new(watch::Sender::default);
static AGAIN: LazyLock<watch::Sender<()>> = LazyLock::new(watch::Sender::default);

/// Something that somebody waits for.
#[derive(Debug, Clone, PartialEq)]
pub struct Coming {
    pub extra: Extra,
    pub size: u64,
    /// From 0 to 1.
    pub done: f32,
    /// It didn't come. It is tried again as long as somebody needs it.
    pub failed: bool,
}

/// Says how to get a package into a file. The file has to be there only if it is the right one, as `hub_release::save`
/// does it.
pub fn fetch_with(
    handle: Handle,
    fetch: impl Fn(Download, PathBuf, Heard) -> BoxFuture<'static, Result<(), String>> + Send + Sync + 'static,
) {
    if WAY.set(Way { handle, fetch: Box::new(fetch) }).is_ok() {
        try_again();
    }
}

/// What didn't come before may come now, such as when the hub can be reached again.
pub fn try_again() {
    AGAIN.send_replace(());
}

/// What is being downloaded now, and what somebody still waits for because it didn't come.
pub fn coming() -> watch::Receiver<Vec<Coming>> {
    COMING.subscribe()
}

fn running() -> MutexGuard<'static, Vec<(Extra, Running)>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Extra {
    /// Its files, which are downloaded if they aren't here yet.
    pub async fn get(self) -> Result<Files, Error> {
        if let Some(files) = self.files() {
            return Ok(files);
        }
        let running = {
            let mut all = running();
            match all.iter().find(|(extra, _)| *extra == self) {
                Some((_, running)) => running.clone(),
                None => {
                    let running = self.start()?;
                    all.push((self, running.clone()));
                    running
                }
            }
        };
        running.await?;
        self.files().ok_or_else(|| Error("the download is gone".into()))
    }

    /// The same, however long it takes. Drop this when nobody needs it any more.
    pub async fn get_sometime(self) -> Files {
        let _wanted = Wanted(self);
        loop {
            let mut again = AGAIN.subscribe();
            match self.get().await {
                Ok(files) => return files,
                Err(error) => tracing::warn!(%error, extra = self.name(), "an extra can't be downloaded"),
            }
            let pause = async {
                match WAY.get() {
                    Some(way) => _ = way.handle.spawn(async { tokio::time::sleep(LATER).await }).await,
                    // Whoever brings one says so.
                    None => std::future::pending().await,
                }
            };
            select(Box::pin(again.changed()), Box::pin(pause)).await;
        }
    }

    /// The same for a thread that has nothing else to do. Nothing if nobody needs it any more, see [`needed`].
    pub fn wait(self, need: Need) -> Option<Files> {
        pollster::block_on(Abortable::new(self.get_sometime(), need.0)).ok()
    }

    fn start(self) -> Result<Running, Error> {
        let (Some(way), Some(folder)) = (WAY.get(), FOLDER.get()) else {
            return Err(Error("the app has only just started".into()));
        };
        let download = self.download().ok_or_else(|| Error(format!("there is no {}", self.name())))?;
        let (size, kept) = (download.size, folder.join(&download.fingerprint));
        let package = folder.join(format!("{}.package", download.fingerprint));
        tell(self, size, 0., false);
        let heard = move |bytes: u64| tell(self, size, bytes as f32 / size.max(1) as f32, false);
        let fetched = (way.fetch)(download, package.clone(), Box::new(heard));
        let task = way.handle.spawn(async move {
            fetched.await?;
            let unpacked = tokio::task::spawn_blocking(move || {
                unpack(&package, &kept).map_err(|error| error.to_string())?;
                std::fs::remove_file(&package).map_err(|error| error.to_string())
            });
            unpacked.await.map_err(|error| error.to_string())?
        });
        let ended = way.handle.spawn(async move {
            let result = task.await.map_err(|error| error.to_string()).flatten();
            running().retain(|(extra, _)| *extra != self);
            match &result {
                Ok(()) => forget(self),
                Err(_) => tell(self, size, 0., true),
            }
            result.map_err(Error)
        });
        Ok(async move { ended.await.unwrap_or_else(|error| Err(Error(error.to_string()))) }.boxed().shared())
    }
}

/// Ends the [`Extra::wait`] of another thread when it is dropped.
pub struct Needed(AbortHandle);

/// What the thread that waits gets.
pub struct Need(AbortRegistration);

pub fn needed() -> (Needed, Need) {
    let (handle, registration) = AbortHandle::new_pair();
    (Needed(handle), Need(registration))
}

impl Drop for Needed {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Nobody needs to read any more that something didn't come once nobody waits for it.
struct Wanted(Extra);

impl Drop for Wanted {
    fn drop(&mut self) {
        COMING.send_if_modified(|all| {
            let before = all.len();
            all.retain(|coming| coming.extra != self.0 || !coming.failed);
            all.len() != before
        });
    }
}

/// Less than this cannot be seen.
const STEP: f32 = 0.01;

fn tell(extra: Extra, size: u64, done: f32, failed: bool) {
    COMING.send_if_modified(|all| {
        let new = Coming { extra, size, done, failed };
        match all.iter_mut().find(|coming| coming.extra == extra) {
            Some(coming) if coming.failed == failed && (0. ..STEP).contains(&(done - coming.done)) => false,
            Some(coming) => {
                *coming = new;
                true
            }
            None => {
                all.push(new);
                true
            }
        }
    });
}

fn forget(extra: Extra) {
    COMING.send_modify(|all| all.retain(|coming| coming.extra != extra));
}
