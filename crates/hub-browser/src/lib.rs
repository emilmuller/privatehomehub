//! A browser without a window, for the AI.
//!
//! It uses a browser that is installed already, such as Chrome or Edge, and gives every conversation a clean one that
//! forgets everything afterwards. Where somebody is signed in, a [`Profile`] remembers that: a browser of its own for one
//! person and one website, which the AI can use nowhere else. The AI reads a page as text in which everything that can be used has a number, and
//! uses it with a real pointer and real keys.
//!
//! - [`Browsers`] starts and stops the program.
//! - [`Tab`] is what one conversation looks at, and [`View`] shows it to people while it is used.
//! - [`Along`] sees every step before it happens and can stop it.
//! - `kept` is what a profile remembers, encrypted while nobody uses it.
//! - `gate` decides how far its pages may reach, which is never to other devices at home.
//! - `page.js` reads pages.

mod cdp;
mod deed;
mod gate;
mod kept;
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

use tokio::sync::Mutex;
use uuid::Uuid;

pub use deed::{Alone, Along, Deed, Plan, Target};
pub use gate::{Internet, Reach, is_this_computer};
pub use hub_protocol::ai::page::{Step, Way};
pub use kept::Profile;
pub use keys::Held;
use program::{Program, Start};
use tab::Home;
pub use tab::{Seen, Tab};
pub use view::{Press, Sight, Size, View};

/// Nobody comes back to a page after this, and a browser takes up a lot of memory.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// Unless somebody is asked about it. People do not look at their phones all the time.
const ASKED: Duration = Duration::from_secs(12 * 60 * 60);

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

/// The profile a browser runs with, or nothing for the clean one.
type Whose = Option<Uuid>;

struct Open {
    tab: Arc<Mutex<Tab>>,
    used: Instant,
}

#[derive(Default)]
struct Inner {
    /// Held on its own while a browser starts or ends, so that nobody waits for the browser of somebody else.
    programs: HashMap<Whose, Arc<Mutex<Option<Program>>>>,
    /// By conversation, which can have a page in several browsers.
    open: HashMap<(Uuid, Whose), Open>,
    /// Which of them a conversation is looking at.
    front: HashMap<Uuid, Whose>,
    is_tidied: bool,
}

impl Inner {
    fn find(&mut self, conversation: Uuid, whose: Whose) -> Option<Arc<Mutex<Tab>>> {
        let open = self.open.get_mut(&(conversation, whose))?;
        open.used = Instant::now();
        let tab = open.tab.clone();
        self.front.insert(conversation, whose);
        Some(tab)
    }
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
    /// `folder` is emptied, except for what a profile left there, see [`Self::tidy`]. `reach` is how far pages may go as
    /// long as nobody decides something else for a [`Tab`].
    pub fn new(folder: PathBuf, reach: Reach) -> Self {
        // Whatever is there is from a hub that was switched off at a bad moment.
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if !kept::is_folder(&entry.file_name().to_string_lossy()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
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
        let whose = *inner.front.get(&conversation)?;
        inner.find(conversation, whose)
    }

    /// The page of a conversation in a browser that knows nobody. It is empty if there was none yet.
    pub async fn tab(&self, conversation: Uuid) -> Result<Arc<Mutex<Tab>>> {
        self.open(conversation, None).await
    }

    /// The page of a conversation in the browser that remembers this.
    pub async fn kept(&self, conversation: Uuid, profile: &Profile) -> Result<Arc<Mutex<Tab>>> {
        self.open(conversation, Some(profile)).await
    }

    async fn open(&self, conversation: Uuid, profile: Option<&Profile>) -> Result<Arc<Mutex<Tab>>> {
        let whose = profile.map(|profile| profile.id);
        let slot = self.inner.lock().await.programs.entry(whose).or_default().clone();
        let mut program = slot.lock().await;
        if !program.as_mut().is_some_and(Program::is_running) {
            self.inner.lock().await.open.retain(|(_, its), _| *its != whose);
            let how = Start {
                folder: &self.folder,
                scale: self.scale,
                profile: profile.map(|profile| (profile, &self.reach)),
            };
            *program = Some(Program::start(how).await?);
        } else if let Some(tab) = self.inner.lock().await.find(conversation, whose) {
            return Ok(tab);
        }
        let running = program.as_ref().ok_or(BrowserError::Gone)?;
        let home = match profile {
            Some(profile) => Home::Kept { gate: running.gate.clone(), site: profile.site.clone() },
            None => Home::Clean(self.reach.clone()),
        };
        let tab = Arc::new(Mutex::new(Tab::open(running.connection.clone(), home).await?));
        let mut inner = self.inner.lock().await;
        inner.open.insert((conversation, whose), Open { tab: tab.clone(), used: Instant::now() });
        inner.front.insert(conversation, whose);
        if !std::mem::replace(&mut inner.is_tidied, true) {
            tokio::spawn(close_when_idle(Arc::downgrade(&self.inner)));
        }
        Ok(tab)
    }

    /// Forgets the pages of a conversation, and everything they have left behind in the clean browser.
    pub async fn close(&self, conversation: Uuid) {
        let mut inner = self.inner.lock().await;
        inner.front.remove(&conversation);
        let closed: Vec<Open> =
            inner.open.extract_if(|(its, _), _| *its == conversation).map(|(_, open)| open).collect();
        drop(inner);
        for open in closed {
            open.tab.lock().await.close().await;
        }
    }

    /// Writes down now what a profile remembers, for example when somebody has just signed in.
    pub async fn note(&self, profile: Uuid) {
        let slot = self.inner.lock().await.programs.get(&Some(profile)).cloned();
        if let Some(slot) = slot
            && let Some(program) = slot.lock().await.as_ref()
        {
            program.note_cookies().await;
        }
    }

    /// Encrypts what a profile has left in the folder, if the hub was switched off at a bad moment.
    pub async fn tidy(&self, profile: &Profile) {
        let slot = self.inner.lock().await.programs.entry(Some(profile.id)).or_default().clone();
        let program = slot.lock().await;
        let folder = kept::folder(&self.folder, profile.id);
        if program.is_none() && folder.exists() {
            let profile = profile.clone();
            if let Ok(Err(error)) = tokio::task::spawn_blocking(move || kept::close(&profile, &folder)).await {
                tracing::error!("What a browser remembers couldn't be encrypted: {error}");
            }
        }
    }

    /// Ends the browser of a profile and removes everything it remembers. Its key is up to whoever has it.
    pub async fn forget(&self, profile: &Profile) {
        let mut inner = self.inner.lock().await;
        let whose = Some(profile.id);
        inner.open.retain(|(_, its), _| *its != whose);
        inner.front.retain(|_, its| *its != whose);
        let slot = inner.programs.entry(whose).or_default().clone();
        drop(inner);
        let mut program = slot.lock().await;
        if let Some(program) = program.take() {
            program.forget().await;
        }
        let _ = tokio::fs::remove_dir_all(kept::folder(&self.folder, profile.id)).await;
        let _ = tokio::fs::remove_file(&profile.file).await;
    }

    pub async fn stop(&self) {
        let mut inner = self.inner.lock().await;
        inner.open.clear();
        inner.front.clear();
        let programs: Vec<_> = inner.programs.drain().map(|(_, slot)| slot).collect();
        drop(inner);
        let stop = async |slot: Arc<Mutex<Option<Program>>>| {
            if let Some(program) = slot.lock().await.take() {
                program.stop().await;
            }
        };
        futures::future::join_all(programs.into_iter().map(stop)).await;
    }
}

async fn close_when_idle(inner: std::sync::Weak<Mutex<Inner>>) {
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let Some(all) = inner.upgrade() else { return };
        let mut inner = all.lock().await;
        // One that cannot be locked is being used right now.
        let is_old = |open: &Open| match open.tab.try_lock() {
            Ok(tab) => open.used.elapsed() > if tab.has_plan() { ASKED } else { IDLE } && !tab.is_watched(),
            Err(_) => false,
        };
        let old: Vec<_> = inner.open.extract_if(|_, open| is_old(open)).collect();
        for ((conversation, whose), _) in &old {
            if inner.front.get(conversation) == Some(whose) {
                inner.front.remove(conversation);
            }
        }
        let programs: Vec<_> = inner.programs.iter().map(|(whose, slot)| (*whose, slot.clone())).collect();
        drop(inner);
        for (_, open) in old {
            open.tab.lock().await.close().await;
        }
        for (whose, slot) in programs {
            // While one starts, it has no page yet.
            let Ok(mut program) = slot.try_lock() else { continue };
            let is_used = all.lock().await.open.keys().any(|(_, its)| *its == whose);
            if !is_used && let Some(program) = program.take() {
                program.stop().await;
            }
        }
        let mut inner = all.lock().await;
        // Whoever else holds one is about to start its browser.
        inner.programs.retain(|_, slot| Arc::strong_count(slot) > 1 || slot.try_lock().is_ok_and(|its| its.is_some()));
        if inner.programs.is_empty() {
            inner.is_tidied = false;
            return;
        }
    }
}
