//! A browser without a window, for the AI.
//!
//! It uses a browser that is installed already, such as Chrome or Edge, and gives every conversation a clean one that
//! forgets everything afterwards. The AI reads a page as text in which everything that can be used has a number, and
//! uses it with a real pointer and real keys.
//!
//! - [`Browsers`] starts and stops the program.
//! - [`Tab`] is what one conversation looks at, and [`View`] shows it to people while it is used.
//! - `gate` decides how far its pages may reach, which is never to other devices at home.
//! - `page.js` reads pages.

mod cdp;
mod gate;
mod keys;
mod program;
mod tab;
mod view;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::sync::Mutex;
use uuid::Uuid;

pub use gate::{Internet, Reach, is_this_computer};
pub use hub_protocol::ai::page::{Step, Way};
pub use keys::Held;
use program::Program;
pub use tab::{Onlooker, Seen, Tab};
pub use view::{Press, Sight, Size, View};

/// Nobody comes back to a page after this, and a browser takes up a lot of memory.
const IDLE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, thiserror::Error)]
pub enum BrowserError {
    #[error("There is no browser on this computer. Install Chrome, Edge, Brave or Chromium")]
    Missing,
    #[error("The browser couldn't be started: {0}")]
    Start(String),
    #[error("The browser was closed. Open the page again")]
    Gone,
    /// In words for whoever uses the page.
    #[error("{0}")]
    Page(String),
    #[error("The browser returned an error: {0}")]
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, BrowserError>;

struct Open {
    tab: Arc<Mutex<Tab>>,
    view: View,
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
    reach: Reach,
    scale: f32,
    inner: Arc<Mutex<Inner>>,
}

impl Browsers {
    /// `folder` is emptied. `reach` is how far pages may go as long as nobody decides something else for a [`Tab`].
    pub fn new(folder: PathBuf, reach: Reach) -> Self {
        // Whatever is there is from a hub that was switched off at a bad moment.
        let _ = std::fs::remove_dir_all(&folder);
        Self { folder, reach, scale: 1., inner: Arc::default() }
    }

    /// How many pixels of the screen show one of a page, for people who look on. The next browser starts with it.
    #[must_use]
    pub fn sharp(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Whether there is a program to browse with.
    pub fn is_there() -> bool {
        program::find().next().is_some()
    }

    /// The page a conversation is looking at, if it is looking at any.
    pub async fn current(&self, conversation: Uuid) -> Option<Arc<Mutex<Tab>>> {
        let mut inner = self.inner.lock().await;
        let open = inner.open.get_mut(&conversation)?;
        open.used = Instant::now();
        Some(open.tab.clone())
    }

    /// To look on, also while the AI works with the page.
    pub async fn view(&self, conversation: Uuid) -> Option<View> {
        self.inner.lock().await.open.get(&conversation).map(|open| open.view.clone())
    }

    /// The same, with an empty page if there is none yet.
    pub async fn tab(&self, conversation: Uuid) -> Result<Arc<Mutex<Tab>>> {
        let mut inner = self.inner.lock().await;
        if !inner.program.as_mut().is_some_and(Program::is_running) {
            inner.open.clear();
            inner.program = Some(Program::start(&self.folder, self.scale).await?);
            tokio::spawn(close_when_idle(Arc::downgrade(&self.inner)));
        }
        if let Some(open) = inner.open.get_mut(&conversation) {
            open.used = Instant::now();
            return Ok(open.tab.clone());
        }
        let connection = inner.program.as_ref().ok_or(BrowserError::Gone)?.connection.clone();
        let tab = Tab::open(connection, self.reach.clone()).await?;
        let (view, tab) = (tab.view(), Arc::new(Mutex::new(tab)));
        inner.open.insert(conversation, Open { tab: tab.clone(), view, used: Instant::now() });
        Ok(tab)
    }

    /// Forgets the page of a conversation, and everything it has left behind.
    pub async fn close(&self, conversation: Uuid) {
        let mut inner = self.inner.lock().await;
        let Some(open) = inner.open.remove(&conversation) else { return };
        if let Some(program) = &inner.program {
            let context = open.tab.lock().await.context.clone();
            let context = json!({ "browserContextId": context });
            let _ = program.connection.call(None, "Target.disposeBrowserContext", context).await;
        }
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
        // One that cannot be locked is being used right now.
        let is_needed = |open: &Open| open.tab.try_lock().map_or(true, |tab| tab.is_watched());
        let is_old = |open: &Open| open.used.elapsed() > IDLE && !is_needed(open);
        let old: Vec<Uuid> = inner.open.iter().filter(|(_, open)| is_old(open)).map(|(id, _)| *id).collect();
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
