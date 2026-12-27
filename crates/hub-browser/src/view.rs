//! Shows people the page that the AI uses, while it does, and lets them use it with their own hands.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, watch};
use url::Url;

use hub_protocol::ai::browser::{PasskeyAnswer, PasskeyAsk};

use crate::{
    BrowserError, Result,
    cdp::{Connection, GONE},
    keys::{Held, Key},
    passkeys::Waiting,
    way_in::Progress,
};

/// How large the window is that a page believes to be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    /// Phones lay pages out in their own way.
    pub is_phone: bool,
}

impl Default for Size {
    fn default() -> Self {
        Self { width: 1280, height: 900, is_phone: false }
    }
}

/// Something new for whoever looks on.
#[derive(Debug, Clone)]
pub enum Sight {
    /// All of the page, as a JPEG.
    Frame(Arc<Vec<u8>>),
    /// The AI is about to press here, in pixels of the page.
    Pointer((f32, f32)),
    /// What is in front now.
    Page { address: String, title: String },
    /// The page is laid out for another window now.
    Size(Size),
    /// How far they are with signing in here.
    SignIn(Progress),
    /// The website asks for one of their passkeys, see [`View::give_passkey`].
    Passkey(PasskeyAsk),
    /// Nothing comes any more.
    Gone,
}

/// What a tab and everybody who looks at it share.
pub(crate) struct Shown {
    /// The page in front.
    pub front: watch::Sender<String>,
    pub size: watch::Sender<Size>,
    pub sights: broadcast::Sender<Sight>,
    /// The page that has its size already, and which one. Held while a picture is taken: the browser goes back to the
    /// size it had before, and would forget a new one.
    pub fitted: Mutex<Option<(String, Size)>>,
    /// Held while the page is filmed, because a page can only be filmed once at a time.
    pub filming: Mutex<()>,
    /// Counts who has come to look on, because everybody wants to begin with a whole picture.
    pub looks: watch::Sender<u64>,
    /// Only the person sees the page and uses it now.
    pub is_private: AtomicBool,
    /// Whether questions that pop up are answered with OK.
    pub says_yes: AtomicBool,
    /// How far somebody is with signing in here.
    pub sign_in: watch::Sender<Progress>,
    /// The page that waits for a passkey, and whether anybody can be asked for one.
    pub passkey: parking_lot::Mutex<Option<Waiting>>,
    pub has_passkeys: AtomicBool,
    /// They have just opened a link themselves, such as one from an email.
    pub has_link: AtomicBool,
    /// When somebody has pressed or written something with their own hands.
    pub used: parking_lot::Mutex<Option<Instant>>,
}

impl Shown {
    pub fn new(size: Size, says_yes: bool) -> Self {
        Self {
            is_private: AtomicBool::new(false),
            says_yes: AtomicBool::new(says_yes),
            front: watch::Sender::default(),
            size: watch::Sender::new(size),
            sights: broadcast::Sender::new(64),
            fitted: Mutex::default(),
            filming: Mutex::default(),
            looks: watch::Sender::default(),
            sign_in: watch::Sender::default(),
            passkey: parking_lot::Mutex::default(),
            has_passkeys: AtomicBool::new(false),
            has_link: AtomicBool::new(false),
            used: parking_lot::Mutex::default(),
        }
    }

    fn is_used_now(&self) {
        *self.used.lock() = Some(Instant::now());
    }

    pub fn waits_for_passkey(&self) -> parking_lot::MutexGuard<'_, Option<Waiting>> {
        self.passkey.lock()
    }

    /// Whether they have opened a link since the last time that somebody has asked.
    pub fn takes_link(&self) -> bool {
        self.has_link.swap(false, Ordering::Relaxed)
    }

    /// Whether somebody has used the page themselves not longer ago than this.
    pub fn is_used(&self, ago: Duration) -> bool {
        self.used.lock().is_some_and(|used| used.elapsed() < ago)
    }

    /// Lets the page have the size that is wanted now, and returns it.
    pub async fn fit(&self, connection: &Connection, session: &str) -> Result<Size> {
        let mut fitted = self.fitted.lock().await;
        let size = *self.size.borrow();
        if fitted.as_ref().is_some_and(|(page, its)| page == session && *its == size) {
            return Ok(size);
        }
        // How many pixels of the screen there are for each one of the page was decided when the browser started, because
        // it only films in full sharpness then.
        let how = json!({
            "width": size.width, "height": size.height, "deviceScaleFactor": 0, "mobile": size.is_phone,
        });
        connection.call(Some(session), "Emulation.setDeviceMetricsOverride", how).await?;
        *fitted = Some((session.into(), size));
        Ok(size)
    }
}

/// A page at rest is shown without any loss after this time. While something moves, speed matters more.
const STILL: Duration = Duration::from_millis(250);
/// So many pictures shortly after each other are a movement.
const MOVEMENT: u32 = 4;

/// A page that cannot be filmed after this many tries in a row will not come back.
const MOST_FAILURES: u32 = 30;

/// What a button of the mouse does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Cheap to clone. It neither waits for the AI nor keeps it waiting.
#[derive(Clone)]
pub struct View {
    pub(crate) connection: Connection,
    pub(crate) shown: Arc<Shown>,
}

impl View {
    /// Everything there is to see from now on.
    pub fn sights(&self) -> broadcast::Receiver<Sight> {
        self.shown.sights.subscribe()
    }

    /// Films the page as long as somebody looks at it, and ends when the browser does.
    pub async fn film(&self) -> Result<()> {
        // Whoever films already does it for this one, too.
        self.shown.looks.send_modify(|looks| *looks += 1);
        let _filming = self.shown.filming.lock().await;
        if self.shown.sights.receiver_count() == 0 {
            return Ok(());
        }
        let result = self.film_all().await;
        if let Err(error) = &result {
            // It also ends this way each time somebody closes the page.
            match error {
                BrowserError::Gone => tracing::debug!("A page is not shown any more: {error}"),
                _ => tracing::warn!("A page is not shown any more: {error}"),
            }
            let _ = self.shown.sights.send(Sight::Gone);
        }
        result
    }

    async fn film_all(&self) -> Result<()> {
        let mut front = self.shown.front.subscribe();
        let mut size = self.shown.size.subscribe();
        let mut looks = self.shown.looks.subscribe();
        let mut failures = 0;
        loop {
            let session = front.borrow_and_update().clone();
            size.mark_unchanged();
            let other = async {
                tokio::select! {
                    changed = front.changed() => changed,
                    changed = size.changed() => changed,
                    changed = looks.changed() => changed,
                }
            };
            let began = Instant::now();
            let result = tokio::select! {
                changed = other => changed.map_err(|_| BrowserError::Gone),
                result = self.film_page(&session) => result,
            };
            if began.elapsed() > Duration::from_secs(1) {
                failures = 0;
            }
            match result {
                Ok(()) => {}
                // While one page takes the place of another, there is none for a moment.
                Err(BrowserError::Protocol(_)) if failures < MOST_FAILURES => {
                    failures += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => return Err(error),
            }
            if self.shown.sights.receiver_count() == 0 {
                return Ok(());
            }
        }
    }

    /// Until nobody looks any more.
    async fn film_page(&self, session: &str) -> Result<()> {
        let mut events = self.connection.events();
        let now = self.shown.fit(&self.connection, session).await?;
        let _ = self.shown.sights.send(Sight::Size(now));
        let _ = self.shown.sights.send(Sight::SignIn(*self.shown.sign_in.borrow()));
        if let Some(waiting) = &*self.shown.waits_for_passkey() {
            let _ = self.shown.sights.send(Sight::Passkey(waiting.ask.clone()));
        }
        self.tell_page(session).await?;
        let film = Film { connection: &self.connection, session };
        film.start(false).await?;
        let (mut is_sharp, mut last_frame, mut fast_ones) = (false, Instant::now(), 0);
        loop {
            let patience = if is_sharp { Duration::from_secs(5) } else { STILL.saturating_sub(last_frame.elapsed()) };
            let event = match tokio::time::timeout(patience, events.recv()).await {
                Ok(Ok(event)) if event.method == GONE => return Err(BrowserError::Gone),
                Ok(Ok(event)) => event,
                Ok(Err(broadcast::error::RecvError::Closed)) => return Err(BrowserError::Gone),
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Err(_) if self.shown.sights.receiver_count() == 0 => return Ok(()),
                Err(_) if is_sharp => continue,
                Err(_) => {
                    film.start(true).await?;
                    (is_sharp, fast_ones) = (true, 0);
                    continue;
                }
            };
            if event.session.as_deref() != Some(session) {
                continue;
            }
            match event.method.as_str() {
                "Page.screencastFrame" => {
                    let is_fast = std::mem::replace(&mut last_frame, Instant::now()).elapsed() < STILL / 2;
                    fast_ones = if is_fast { fast_ones + 1 } else { 0 };
                    if is_sharp && fast_ones == MOVEMENT {
                        film.start(false).await?;
                        is_sharp = false;
                    }
                    // The next one only comes once this one was seen, so a slow computer never falls behind.
                    let seen = json!({ "sessionId": event.params["sessionId"] });
                    self.connection.tell(Some(session), "Page.screencastFrameAck", seen);
                    if let Ok(picture) = STANDARD.decode(event.params["data"].as_str().unwrap_or_default()) {
                        let _ = self.shown.sights.send(Sight::Frame(Arc::new(picture)));
                    }
                }
                "Page.loadEventFired" | "Page.navigatedWithinDocument" => self.tell_page(session).await?,
                _ => {}
            }
        }
    }

    async fn tell_page(&self, session: &str) -> Result<()> {
        let history = self.connection.call(Some(session), "Page.getNavigationHistory", json!({})).await?;
        let now = history["currentIndex"].as_u64().and_then(|now| usize::try_from(now).ok()).unwrap_or(0);
        let text = |name: &str| history["entries"][now][name].as_str().unwrap_or_default().to_owned();
        let _ = self.shown.sights.send(Sight::Page { address: text("url"), title: text("title") });
        Ok(())
    }

    /// How far somebody is with signing in here, from now on.
    pub fn sign_in(&self) -> watch::Receiver<Progress> {
        self.shown.sign_in.subscribe()
    }

    /// Answers [`Sight::Passkey`]. Without an answer, the page hears that they don't want to.
    pub fn give_passkey(&self, id: u64, answer: Option<&PasskeyAnswer>) {
        let waiting = self.shown.waits_for_passkey().take_if(|waiting| waiting.ask.id == id);
        if let Some(waiting) = waiting {
            self.shown.is_used_now();
            waiting.answer(&self.connection, answer);
        }
    }

    /// The AI sees the page in this size too.
    pub fn set_size(&self, size: Size) {
        self.shown.size.send_if_modified(|now| {
            let is_other = *now != size;
            *now = size;
            is_other
        });
    }

    /// Whether both show the same tab.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shown, &other.shown)
    }

    /// Whether only the person may see this. Whoever passes it on has to make sure of that.
    pub fn is_private(&self) -> bool {
        self.shown.is_private.load(Ordering::Relaxed)
    }

    /// Opens an address for the person, wherever it is.
    pub fn open(&self, address: &str) {
        if matches!(Url::parse(address).map(|url| url.scheme().to_owned()).as_deref(), Ok("http" | "https")) {
            self.shown.has_link.store(true, Ordering::Relaxed);
            self.shown.is_used_now();
            self.tell("Page.navigate", json!({ "url": address }));
        }
    }

    pub fn back(&self) {
        self.tell("Runtime.evaluate", json!({ "expression": "history.back()" }));
    }

    pub fn size(&self) -> Size {
        *self.shown.size.borrow()
    }

    pub fn reload(&self) {
        self.tell("Page.reload", json!({ "ignoreCache": true }));
    }

    /// The pointer is there now. `drags` with its button held down.
    pub fn point(&self, at: (f32, f32), drags: bool) {
        let (button, buttons) = if drags { ("left", 1) } else { ("none", 0) };
        let event = json!({ "type": "mouseMoved", "x": at.0, "y": at.1, "button": button, "buttons": buttons });
        self.tell("Input.dispatchMouseEvent", event);
    }

    /// Puts a text where the person writes.
    pub fn write(&self, text: &str) {
        self.shown.is_used_now();
        self.tell("Input.insertText", json!({ "text": text }));
    }

    /// `times` is 2 for the second press of a double click.
    pub fn press(&self, press: Press, at: (f32, f32), times: usize) {
        self.press_with(MouseButton::Left, press, at, times);
    }

    pub fn press_with(&self, button: MouseButton, press: Press, at: (f32, f32), times: usize) {
        self.shown.is_used_now();
        let kind = if press == Press::Down { "mousePressed" } else { "mouseReleased" };
        let (button, held) = match button {
            MouseButton::Left => ("left", 1),
            MouseButton::Right => ("right", 2),
            MouseButton::Middle => ("middle", 4),
        };
        let buttons = if press == Press::Down { held } else { 0 };
        let event = json!({
            "type": kind, "x": at.0, "y": at.1, "button": button, "buttons": buttons, "clickCount": times,
        });
        self.tell("Input.dispatchMouseEvent", event);
    }

    pub fn scroll(&self, at: (f32, f32), by: (f32, f32)) {
        let event = json!({ "type": "mouseWheel", "x": at.0, "y": at.1, "deltaX": -by.0, "deltaY": -by.1 });
        self.tell("Input.dispatchMouseEvent", event);
    }

    /// A key as browsers call it, such as `Enter` or `a`, what it writes if it writes something, and whether it goes
    /// down or up.
    pub fn key(&self, key: &str, text: Option<&str>, held: Held, press: Press) {
        self.press_key(&Key::new(key, text, held), press);
    }

    /// The same key once more, because somebody keeps it down.
    pub fn key_again(&self, key: &str, text: Option<&str>, held: Held) {
        self.keep_down(&Key::new(key, text, held));
    }

    pub fn press_key(&self, key: &Key, press: Press) {
        self.shown.is_used_now();
        self.tell("Input.dispatchKeyEvent", key.event(press));
    }

    pub fn keep_down(&self, key: &Key) {
        let mut event = key.event(Press::Down);
        event["autoRepeat"] = true.into();
        self.tell("Input.dispatchKeyEvent", event);
    }

    fn tell(&self, method: &str, params: Value) {
        let session = self.shown.front.borrow().clone();
        self.connection.tell(Some(&session), method, params);
    }
}

/// A film that ends when nobody makes it any more, also when somebody just stops looking. The browser would not begin a
/// new one with a whole picture otherwise.
struct Film<'a> {
    connection: &'a Connection,
    session: &'a str,
}

impl Film<'_> {
    /// Can be called again to go on in another way.
    async fn start(&self, is_sharp: bool) -> Result<()> {
        // It would keep the old way otherwise.
        self.connection.tell(Some(self.session), "Page.stopScreencast", json!({}));
        let how = if is_sharp { json!({ "format": "png" }) } else { json!({ "format": "jpeg", "quality": 88 }) };
        self.connection.call(Some(self.session), "Page.startScreencast", how).await.map(drop)
    }
}

impl Drop for Film<'_> {
    fn drop(&mut self) {
        self.connection.tell(Some(self.session), "Page.stopScreencast", json!({}));
    }
}
