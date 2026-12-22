//! A browser without a window, for the hub's AI.
//!
//! It uses a browser that is installed already, such as Chrome or Edge, and gives every conversation a clean one that
//! forgets everything afterwards. The AI reads a page as text in which everything that can be used has a number, and
//! uses it with a real pointer and real keys.
//!
//! - [`Browsers`] starts and stops the program.
//! - [`Tab`] is what one conversation looks at.
//! - `gate` keeps it away from devices at home.
//! - `page.js` reads pages.

mod cdp;
mod gate;
mod program;
mod tab;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::sync::Mutex;
use uuid::Uuid;

use program::Program;
pub use tab::{Seen, Step, Tab, Way};

/// Nobody comes back to a page after this, and a browser takes up a lot of memory.
const IDLE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, thiserror::Error)]
pub enum BrowserError {
    #[error(
        "There is no browser on the computer of the hub. Chrome, Edge, Brave or Chromium has to be installed there"
    )]
    Missing,
    #[error("The browser could not be started: {0}")]
    Start(String),
    #[error("The browser was closed. Open the page again")]
    Gone,
    /// In words for whoever uses the page.
    #[error("{0}")]
    Page(String),
    #[error("The browser refused: {0}")]
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, BrowserError>;

struct Open {
    tab: Arc<Mutex<Tab>>,
    used: Instant,
}

#[derive(Default)]
struct Inner {
    program: Option<Program>,
    /// By conversation.
    open: HashMap<Uuid, Open>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Browsers {
    folder: PathBuf,
    only_public: bool,
    inner: Arc<Mutex<Inner>>,
}

impl Browsers {
    /// `folder` is emptied. `only_public` is only ever false in tests.
    pub fn new(folder: PathBuf, only_public: bool) -> Self {
        // Whatever is there is from a hub that was switched off at a bad moment.
        let _ = std::fs::remove_dir_all(&folder);
        Self { folder, only_public, inner: Arc::default() }
    }

    /// Whether there is a program to browse with.
    pub fn is_there() -> bool {
        program::find().is_some()
    }

    /// The page a conversation is looking at, if it is looking at any.
    pub async fn current(&self, conversation: Uuid) -> Option<Arc<Mutex<Tab>>> {
        let mut inner = self.inner.lock().await;
        let open = inner.open.get_mut(&conversation)?;
        open.used = Instant::now();
        Some(open.tab.clone())
    }

    /// The same, with an empty page if there is none yet.
    pub async fn tab(&self, conversation: Uuid) -> Result<Arc<Mutex<Tab>>> {
        let mut inner = self.inner.lock().await;
        if !inner.program.as_mut().is_some_and(Program::is_running) {
            inner.open.clear();
            inner.program = Some(Program::start(&self.folder, self.only_public).await?);
            tokio::spawn(close_when_idle(Arc::downgrade(&self.inner)));
        }
        if let Some(open) = inner.open.get_mut(&conversation) {
            open.used = Instant::now();
            return Ok(open.tab.clone());
        }
        let connection = inner.program.as_ref().ok_or(BrowserError::Gone)?.connection.clone();
        let tab = Arc::new(Mutex::new(Tab::open(connection).await?));
        inner.open.insert(conversation, Open { tab: tab.clone(), used: Instant::now() });
        Ok(tab)
    }

    pub async fn stop(&self) {
        let mut inner = self.inner.lock().await;
        inner.open.clear();
        if let Some(program) = inner.program.take() {
            program.stop().await;
        }
    }
}

async fn close_when_idle(inner: std::sync::Weak<Mutex<Inner>>) {
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let Some(inner) = inner.upgrade() else { return };
        let mut inner = inner.lock().await;
        let Some(connection) = inner.program.as_ref().map(|program| program.connection.clone()) else { return };
        let old: Vec<Uuid> =
            inner.open.iter().filter(|(_, open)| open.used.elapsed() > IDLE).map(|(id, _)| *id).collect();
        for id in old {
            if let Some(open) = inner.open.remove(&id) {
                let context = open.tab.lock().await.context.clone();
                let _ =
                    connection.call(None, "Target.disposeBrowserContext", json!({ "browserContextId": context })).await;
            }
        }
        if inner.open.is_empty()
            && let Some(program) = inner.program.take()
        {
            program.stop().await;
            return;
        }
    }
}
