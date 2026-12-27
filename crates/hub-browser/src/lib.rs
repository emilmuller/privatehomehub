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
//! - [`Sealed`] is a program of the AI in a page that reaches nothing, for games, 3D and whatever else moves by itself.
//! - [`WayIn`] is how somebody signs in on a website, so that the hub does the same steps the next time.
//! - `passkeys` lets pages ask for the passkeys of whoever signs in.
//! - `gate` decides how far its pages may reach, which is never to other devices at home.
//! - `page.js` reads pages.

mod cdp;
mod deed;
mod gate;
mod kept;
mod keys;
mod passkeys;
mod program;
mod sealed;
mod tab;
mod view;
mod way_in;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use hub_sealed::{Begin, Said};
use tokio::sync::{Mutex, mpsc};
use uuid::Uuid;

pub use deed::{Alone, Along, Deed, Plan, Target, may_act};
pub use gate::{Internet, Reach, ThisComputer, is_this_computer};
pub use hub_protocol::ai::{
    browser::{PasskeyAnswer, PasskeyAsk, Verifies},
    page::{Step, Way},
};
pub use kept::{Keep, Profile};
pub use keys::{Held, Key, in_browsers};
use program::{Program, Seals, Start};
pub use sealed::{Files, Sealed};
use tab::Home;
pub use tab::{Seen, Tab};
pub use view::{MouseButton, Press, Sight, Size, View};
pub use way_in::{Does, Helps, Progress, Turn, WayIn};

/// Nobody comes back to a page after this, and a browser takes up a lot of memory.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// Unless somebody is asked about it. People do not look at their phones all the time.
const ASKED: Duration = Duration::from_secs(12 * 60 * 60);
/// A page that takes longer to get ready for a sign-in never will.
const LONGEST_START: Duration = Duration::from_secs(10);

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
    /// The same for whoever looks on, who must not wait until the AI is done with a step.
    view: View,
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
    sealing: Arc<Mutex<Sealing>>,
}

/// A browser only for programs of the AI, so that none of them is ever close to a page where somebody is signed in.
#[derive(Default)]
struct Sealing {
    program: Option<Program>,
    /// Those that run in it. Without any, it ends.
    running: Vec<Weak<()>>,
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
    language: Option<&'static str>,
    sounds: bool,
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
        Self { folder, reach, scale: 1., sounds: false, language: None, inner: Arc::default() }
    }

    /// How many pixels of the screen show one of a page, for people who look on. The next browser starts with it.
    #[must_use]
    pub fn sharp(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// The language in which pages write days and times, such as `en-GB`. Without it, that of the system decides.
    #[must_use]
    pub fn speaking(mut self, language: &'static str) -> Self {
        self.language = Some(language);
        self
    }

    /// Lets people hear the programs of the AI, see [`Self::seal`].
    #[must_use]
    pub fn loud(mut self) -> Self {
        self.sounds = true;
        self
    }

    /// Whether there is a program to browse with.
    pub fn is_there() -> bool {
        program::find().next().is_some()
    }

    /// Starts a program of the AI, and gives back what it says. Nobody can sign in anywhere in it, and it is in none of
    /// the conversations here.
    pub async fn seal(&self, begin: &Begin, size: Size, files: Files) -> Result<(Sealed, mpsc::Receiver<Said>)> {
        let slot = self.inner.lock().await.sealing.clone();
        let mut sealing = slot.lock().await;
        if !sealing.program.as_mut().is_some_and(Program::is_running) {
            let how = Start {
                folder: &self.folder,
                scale: self.scale,
                language: self.language,
                profile: None,
                seals: Some(Seals { sounds: self.sounds }),
            };
            sealing.program = Some(Program::start(how).await?);
        }
        let running = sealing.program.as_ref().ok_or(BrowserError::Gone)?;
        let way_out = format!("http://{}", running.gate.address);
        let (sealed, said) = Sealed::start(running.connection.clone(), way_out, begin, size, files).await?;
        sealing.running.retain(|life| life.strong_count() > 0);
        sealing.running.push(sealed.life());
        drop(sealing);
        let mut inner = self.inner.lock().await;
        if !std::mem::replace(&mut inner.is_tidied, true) {
            tokio::spawn(close_when_idle(Arc::downgrade(&self.inner)));
        }
        Ok((sealed, said))
    }

    /// The page a conversation is looking at, if it is looking at any.
    pub async fn current(&self, conversation: Uuid) -> Option<Arc<Mutex<Tab>>> {
        let mut inner = self.inner.lock().await;
        let whose = *inner.front.get(&conversation)?;
        inner.find(conversation, whose)
    }

    /// The same page for whoever looks on. It never waits for the AI.
    pub async fn view(&self, conversation: Uuid) -> Option<View> {
        let inner = self.inner.lock().await;
        let whose = *inner.front.get(&conversation)?;
        inner.open.get(&(conversation, whose)).map(|open| open.view.clone())
    }

    /// The person has pressed something on the page, which can have opened another one. Then that one is in front.
    pub async fn follow(&self, conversation: Uuid) {
        let Some(tab) = self.current(conversation).await else { return };
        tokio::time::sleep(Duration::from_millis(250)).await;
        // While the AI does a step, it follows new pages itself.
        if let Ok(mut tab) = tab.try_lock()
            && let Err(error) = tab.follow().await
        {
            tracing::debug!("A new page couldn't be shown: {error}");
        }
    }

    /// Nobody waits for the person here any more, neither for a yes nor until they are done with a page.
    pub async fn take_back(&self, conversation: Uuid) {
        let inner = self.inner.lock().await;
        let tabs: Vec<_> =
            inner.open.iter().filter(|((its, _), _)| *its == conversation).map(|(_, open)| open.tab.clone()).collect();
        drop(inner);
        for tab in tabs {
            let mut tab = tab.lock().await;
            tab.drop_plan();
            tab.set_private(false);
        }
    }

    /// The page of a conversation in a browser that knows nobody. It is empty if there was none yet.
    pub async fn tab(&self, conversation: Uuid) -> Result<Arc<Mutex<Tab>>> {
        self.open(conversation, None).await
    }

    /// The page of a conversation in the browser that remembers this.
    pub async fn kept(&self, conversation: Uuid, profile: &Profile) -> Result<Arc<Mutex<Tab>>> {
        self.open(conversation, Some(profile)).await
    }

    /// Somebody signs in on the page of this conversation now, and can begin as soon as this returns. See
    /// [`View::sign_in`] for how far that is, and [`Tab::way_in`] for the end of it.
    pub async fn lead_in(&self, conversation: Uuid, known: Option<WayIn>, helps: Helps) -> Result<()> {
        let tab = self.current(conversation).await.ok_or(BrowserError::Gone)?;
        let is_listening = tab.lock().await.lead_in(Arc::downgrade(&tab), known, helps);
        // A page that can't be listened to is still there to sign in.
        let _ = tokio::time::timeout(LONGEST_START, is_listening).await;
        Ok(())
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
                language: self.language,
                profile: profile.map(|profile| (profile, &self.reach)),
                seals: None,
            };
            *program = Some(Program::start(how).await?);
        } else if let Some(tab) = self.inner.lock().await.find(conversation, whose) {
            return Ok(tab);
        }
        let running = program.as_ref().ok_or(BrowserError::Gone)?;
        let home = match profile {
            Some(profile) => Home::Kept { gate: running.gate.clone(), sites: profile.sites.clone() },
            None => Home::Clean(self.reach.clone()),
        };
        let tab = Tab::open(running.connection.clone(), home).await?;
        let view = tab.view();
        let tab = Arc::new(Mutex::new(tab));
        let mut inner = self.inner.lock().await;
        inner.open.insert((conversation, whose), Open { tab: tab.clone(), view, used: Instant::now() });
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

    /// Encrypts what profiles have left in the folder, if the hub was switched off at a bad moment. What belongs to none
    /// of these is removed.
    pub async fn tidy(&self, all: &[Profile]) {
        for id in kept::left_in(&self.folder) {
            let slot = self.inner.lock().await.programs.entry(Some(id)).or_default().clone();
            let program = slot.lock().await;
            if program.is_some() {
                continue;
            }
            let folder = kept::folder(&self.folder, id);
            let result = match all.iter().find(|profile| profile.id == id) {
                Some(profile) => kept::close(profile, &folder).await,
                None => tokio::fs::remove_dir_all(&folder).await,
            };
            if let Err(error) = result {
                tracing::error!("What a browser has left couldn't be put away: {error}");
            }
        }
    }

    /// Ends the browser of a profile, so that everything it remembers is encrypted. It can be used again.
    pub async fn put_away(&self, profile: Uuid) {
        if let Some(program) = self.take(profile).await.lock().await.take() {
            program.stop().await;
        }
    }

    /// Closes all pages in the browser of a profile and returns where the browser itself is.
    async fn take(&self, profile: Uuid) -> Arc<Mutex<Option<Program>>> {
        let mut inner = self.inner.lock().await;
        let whose = Some(profile);
        inner.open.retain(|(_, its), _| *its != whose);
        inner.front.retain(|_, its| *its != whose);
        inner.programs.entry(whose).or_default().clone()
    }

    /// Ends the browser of a profile and removes everything it has on the disk. What is kept is up to whoever keeps it.
    pub async fn forget(&self, profile: Uuid) {
        let slot = self.take(profile).await;
        let mut program = slot.lock().await;
        if let Some(program) = program.take() {
            program.forget().await;
        }
        let _ = tokio::fs::remove_dir_all(kept::folder(&self.folder, profile)).await;
    }

    pub async fn stop(&self) {
        let mut inner = self.inner.lock().await;
        inner.open.clear();
        inner.front.clear();
        let programs: Vec<_> = inner.programs.drain().map(|(_, slot)| slot).collect();
        let sealing = std::mem::take(&mut inner.sealing);
        drop(inner);
        let sealing = sealing.lock().await.program.take();
        if let Some(program) = sealing {
            program.stop().await;
        }
        let stop = async |slot: Arc<Mutex<Option<Program>>>| {
            if let Some(program) = slot.lock().await.take() {
                program.stop().await;
            }
        };
        futures::future::join_all(programs.into_iter().map(stop)).await;
    }
}

async fn close_when_idle(inner: Weak<Mutex<Inner>>) {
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
        let sealing = inner.sealing.clone();
        drop(inner);
        if let Ok(mut sealing) = sealing.try_lock() {
            sealing.running.retain(|life| life.strong_count() > 0);
            if sealing.running.is_empty()
                && let Some(program) = sealing.program.take()
            {
                program.stop().await;
            }
        }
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
        let seals = sealing.try_lock().is_ok_and(|sealing| sealing.program.is_none());
        if inner.programs.is_empty() && seals {
            inner.is_tidied = false;
            return;
        }
    }
}
