//! What one conversation looks at.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak, atomic::Ordering},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use hub_internet::ONLY_FOR_ADULTS;
use hub_protocol::ai::page::Step;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, broadcast, oneshot},
    task::JoinHandle,
};
use url::Url;

use crate::{
    BrowserError, Result,
    cdp::{Connection, Event, GONE},
    deed::{Alone, Along, Deed, Plan, Target as Used},
    gate::{Gate, Internet, Reach, ThisComputer, is_this_computer},
    keys::Key,
    passkeys,
    view::{Press, Shown, Sight, Size, View},
    way_in::{self, Helps, Progress, Usher, WayIn},
};

pub(crate) const SCRIPT: &str = include_str!("page.js");
/// A page counts as finished when nothing on it has moved for this long.
const QUIET: u32 = 350;
const LONGEST_REST: u32 = 6000;
const LONGEST_LOAD: Duration = Duration::from_secs(25);

/// A page as text.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Seen {
    pub title: String,
    pub address: String,
    pub text: String,
    /// What happened that cannot be seen on the page, such as a message that popped up.
    #[serde(default)]
    pub notes: Vec<String>,
    /// What programs on the page wrote for whoever makes it, and what went wrong there. Only for pages on this computer.
    #[serde(default)]
    pub console: Vec<String>,
}

/// One page, and the frames in it that come from other websites. The browser treats those as pages of their own.
#[derive(Clone)]
struct Page {
    target: String,
    session: String,
    /// What says there whether there are passkeys, as the browser calls it.
    passkeys: String,
}

/// What a tab belongs to.
pub(crate) enum Home {
    /// It knows nobody and forgets everything when it closes.
    Clean(Reach),
    /// It shares what the browser remembers, and so belongs to the websites that somebody is signed in to with it.
    Kept { gate: Arc<Gate>, sites: Vec<String> },
}

pub struct Tab {
    connection: Connection,
    /// What it shares with no other tab, if there is something.
    context: Option<String>,
    /// The websites that somebody is signed in to here. The AI neither reads nor uses any other here, because what stands
    /// there could be meant to misuse the sign-in. Empty for a clean one, which may go anywhere.
    sites: Vec<String>,
    /// The last one is in front. Links can open new ones.
    pages: Vec<Page>,
    /// Frames with something in them, in the order they were read. Their numbers begin at [`FRAME`] times their place.
    frames: Vec<Page>,
    /// The page as it was read the last time.
    text: String,
    /// What somebody is asked about right now.
    planned: Option<Plan>,
    /// It was loaded once more since then, so its numbers are gone.
    is_anew: bool,
    news: Arc<Mutex<News>>,
    listener: JoinHandle<()>,
    gate: Arc<Gate>,
    /// For people who look on.
    shown: Arc<Shown>,
    /// Goes along while somebody signs in.
    usher: Option<Usher>,
}

/// What happened that the page itself does not show.
#[derive(Default)]
struct News {
    notes: Vec<String>,
    /// Lines in the console, and how often each was said in a row.
    console: Vec<(String, usize)>,
    /// Hosts that the gate refused and that no page has complained about yet. Browsers ask for some on their own.
    refused: Vec<String>,
    /// The pages it is about, because every tab hears of everything in the browser.
    sessions: HashSet<String>,
}

/// More than this in the console is the same again and again.
const MOST_LINES: usize = 60;

impl News {
    fn say(&mut self, line: String) {
        if let Some((last, times)) = self.console.last_mut()
            && *last == line
        {
            *times += 1;
        } else if self.console.len() < MOST_LINES {
            self.console.push((line, 1));
        }
    }

    /// The refused hosts that a page could not load something from, which its console says.
    fn take_missed(&mut self) -> Vec<String> {
        let is_missed = |host: &mut String| self.console.iter().any(|(line, _)| line.contains(host.as_str()));
        self.refused.extract_if(.., is_missed).collect()
    }
}

#[derive(Deserialize)]
struct Target {
    #[serde(rename = "targetId")]
    id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
    #[serde(rename = "browserContextId", default)]
    context: String,
    /// The page that has opened it.
    #[serde(rename = "openerId", default)]
    opener: String,
    #[serde(rename = "parentFrameId", default)]
    parent: String,
}

fn note_frames(tree: &Value, known: &mut HashSet<String>) {
    known.extend(tree["frame"]["id"].as_str().map(str::to_owned));
    for child in tree["childFrames"].as_array().into_iter().flatten() {
        note_frames(child, known);
    }
}

/// Numbers in the first frame are 10001 and up, in the second 20001 and up.
const FRAME: u32 = 10_000;
const MOST_FRAMES: usize = 6;

impl Drop for Tab {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl Tab {
    pub(crate) async fn open(connection: Connection, home: Home) -> Result<Self> {
        let (gate, context, sites) = match home {
            Home::Clean(reach) => {
                let gate = Gate::open(reach).await.map_err(|error| BrowserError::Start(error.to_string()))?;
                // Addresses on this computer would go around the proxy otherwise.
                let apart = json!({
                    "disposeOnDetach": true, "proxyServer": format!("http://{}", gate.address),
                    "proxyBypassList": "<-loopback>",
                });
                let made = connection.call(None, "Target.createBrowserContext", apart).await?;
                let context = made["browserContextId"].as_str().unwrap_or_default().to_owned();
                (Arc::new(gate), Some(context), Vec::new())
            }
            Home::Kept { gate, sites } => (gate, None, sites),
        };
        let mut deny = json!({ "behavior": "deny" });
        let mut blank = json!({ "url": "about:blank", "width": 1280, "height": 900, "newWindow": true });
        if let Some(context) = &context {
            deny["browserContextId"] = context.as_str().into();
            blank["browserContextId"] = context.as_str().into();
        }
        connection.call(None, "Browser.setDownloadBehavior", deny).await?;
        let news = Arc::<Mutex<News>>::default();
        let shown = Arc::new(Shown::new(Size::default(), sites.is_empty()));
        let listener = tokio::spawn(listen(connection.clone(), news.clone(), shown.clone()));
        let mut tab = Self {
            connection,
            context,
            sites,
            pages: vec![],
            frames: vec![],
            text: String::new(),
            planned: None,
            is_anew: false,
            news,
            listener,
            gate,
            shown,
            usher: None,
        };
        let made = tab.connection.call(None, "Target.createTarget", blank).await?;
        tab.bring(made["targetId"].as_str().unwrap_or_default()).await?;
        Ok(tab)
    }

    /// Closes its pages, and forgets everything if it is a clean one.
    pub(crate) async fn close(&mut self) {
        self.usher = None;
        match &self.context {
            Some(context) => {
                let context = json!({ "browserContextId": context });
                let _ = self.connection.call(None, "Target.disposeBrowserContext", context).await;
            }
            None => {
                for page in std::mem::take(&mut self.pages) {
                    let _ = self.connection.call(None, "Target.closeTarget", json!({ "targetId": page.target })).await;
                }
            }
        }
    }

    /// The website that somebody is signed in to here.
    pub fn site(&self) -> Option<&str> {
        self.sites.first().map(String::as_str)
    }

    pub(crate) fn sites(&self) -> &[String] {
        &self.sites
    }

    /// Somebody signs in here now. `me` is this tab, and `known` how they did it before. What it returns says when they
    /// can begin.
    pub(crate) fn lead_in(
        &mut self,
        me: Weak<Mutex<Self>>,
        known: Option<WayIn>,
        helps: Helps,
    ) -> oneshot::Receiver<()> {
        self.shown.sign_in.send_replace(Progress::ByHand);
        let (usher, is_listening) = Usher::begin(self.connection.clone(), self.shown.clone(), me, known, helps);
        self.usher = Some(usher);
        is_listening
    }

    /// Somebody is signed in now. Returns how they did it, to do the same the next time.
    pub async fn way_in(&mut self) -> Option<WayIn> {
        let usher = self.usher.take()?;
        let _ = self.follow().await;
        let address = self.address().await.ok();
        usher.end(address.as_ref().map(Url::as_str), &self.sites).await
    }

    /// The page in front and the frames in it, as the browser calls them.
    pub(crate) async fn in_front(&self) -> Result<Vec<String>> {
        let page = self.front()?.target.clone();
        let frames = self.frames_in_front().await?.into_iter().map(|frame| frame.id);
        Ok(std::iter::once(page).chain(frames).take(MOST_FRAMES + 1).collect())
    }

    /// Whether the AI may read and use this address here.
    pub fn may_use(&self, address: &str) -> bool {
        self.sites.is_empty() || hub_sites::site(address).is_some_and(|site| self.sites.contains(&site))
    }

    /// Only the person uses the page and sees it, until this is taken back. Meanwhile, the AI gets nothing from it.
    pub fn set_private(&self, is_private: bool) {
        self.shown.is_private.store(is_private, Ordering::Relaxed);
    }

    pub fn is_private(&self) -> bool {
        self.shown.is_private.load(Ordering::Relaxed)
    }

    fn check_private(&self) -> Result<()> {
        if self.is_private() {
            return Err(BrowserError::Page("The person is using this page right now, so you can't".into()));
        }
        Ok(())
    }

    /// Where the page is, if that is another website than the one this tab belongs to.
    async fn strange_host(&self) -> Result<Option<String>> {
        if self.sites.is_empty() {
            return Ok(None);
        }
        let address = self.address().await?;
        Ok(if address.scheme() == "about" || self.may_use(address.as_str()) {
            None
        } else {
            Some(address.host_str().unwrap_or(address.scheme()).to_owned())
        })
    }

    /// For somebody who wants to see what the AI sees, and use it with their own hands.
    pub fn view(&self) -> View {
        View { connection: self.connection.clone(), shown: self.shown.clone() }
    }

    /// Lays the pages out for a window of this size, from now on.
    pub async fn resize(&self, size: Size) -> Result<()> {
        self.view().set_size(size);
        self.fit().await
    }

    async fn fit(&self) -> Result<()> {
        self.shown.fit(&self.connection, &self.front()?.session).await.map(|_| ())
    }

    pub fn is_watched(&self) -> bool {
        self.shown.sights.receiver_count() > 0
    }

    pub fn reach(&self) -> Reach {
        self.gate.reach()
    }

    pub fn set_reach(&self, reach: Reach) {
        self.gate.set_reach(reach);
    }

    /// Puts a page in front of all others.
    async fn bring(&mut self, target: &str) -> Result<()> {
        let page = self.attach(target).await?;
        self.shown.fit(&self.connection, &page.session).await?;
        self.shown.front.send_replace(page.session.clone());
        self.pages.push(page);
        Ok(())
    }

    async fn attach(&self, target: &str) -> Result<Page> {
        let attach = json!({ "targetId": target, "flatten": true });
        let attached = self.connection.call(None, "Target.attachToTarget", attach).await?;
        let session = attached["sessionId"].as_str().unwrap_or_default().to_owned();
        self.news.lock().await.sessions.insert(session.clone());
        self.connection.call(Some(&session), "Page.enable", json!({})).await?;
        let passkeys = self.say_passkeys(&session).await?;
        let page = Page { target: target.into(), session, passkeys };
        if self.reach().this_computer == ThisComputer::Everything {
            // Whoever makes a page wants to know what goes wrong on it.
            self.connection.call(Some(&page.session), "Runtime.enable", json!({})).await?;
            self.connection.call(Some(&page.session), "Log.enable", json!({})).await?;
        }
        Ok(page)
    }

    async fn say_passkeys(&self, session: &str) -> Result<String> {
        let script = passkeys::script(self.shown.has_passkeys.load(Ordering::Relaxed));
        let first = json!({ "source": script, "runImmediately": true });
        let first = self.connection.call(Some(session), "Page.addScriptToEvaluateOnNewDocument", first).await?;
        Ok(first["identifier"].as_str().unwrap_or_default().to_owned())
    }

    /// Whether pages may ask for passkeys from now on, because somebody looks on who can be asked. Only for pages that they
    /// open next.
    pub async fn let_passkeys(&mut self, may: bool) -> Result<()> {
        if self.shown.has_passkeys.swap(may, Ordering::Relaxed) == may {
            return Ok(());
        }
        for at in 0..self.pages.len() {
            let Page { session, passkeys, .. } = self.pages[at].clone();
            let old = json!({ "identifier": passkeys });
            self.connection.call(Some(&session), "Page.removeScriptToEvaluateOnNewDocument", old).await?;
            self.pages[at].passkeys = self.say_passkeys(&session).await?;
        }
        Ok(())
    }

    fn front(&self) -> Result<&Page> {
        self.pages.last().ok_or(BrowserError::Gone)
    }

    /// The address in front, for deciding what may be done there.
    pub async fn address(&self) -> Result<Url> {
        let info = json!({ "targetId": self.front()?.target });
        let info = self.connection.call(None, "Target.getTargetInfo", info).await?;
        let address = info["targetInfo"]["url"].as_str().unwrap_or("about:blank");
        Url::parse(address).map_err(|error| BrowserError::Page(error.to_string()))
    }

    pub async fn go_to(&mut self, address: &str) -> Result<()> {
        self.check_private()?;
        self.planned = None;
        let url = Url::parse(address).map_err(|_| BrowserError::Page(format!("{address} isn't a web address")))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(BrowserError::Page("Only web pages can be opened".into()));
        }
        if !self.may_use(address) {
            let sites = self.sites.join(", ");
            return Err(BrowserError::Page(format!("This browser is signed in to {sites} and opens nothing else")));
        }
        let session = self.front()?.session.clone();
        self.is_anew = true;
        let went = self.connection.call(Some(&session), "Page.navigate", json!({ "url": url.as_str() })).await?;
        match went["errorText"].as_str() {
            Some("net::ERR_ABORTED") => {
                Err(BrowserError::Page("This is a file to download, not a page. Try open".into()))
            }
            Some("net::ERR_TUNNEL_CONNECTION_FAILED" | "net::ERR_PROXY_CONNECTION_FAILED") => {
                let reason = match self.reach().internet {
                    Internet::ForAChild if hub_adult_sites::is_adult(address) => {
                        return Err(BrowserError::Page(ONLY_FOR_ADULTS.into()));
                    }
                    Internet::Everywhere | Internet::ForAChild => "Only the public internet can be opened",
                    Internet::Only(_) => "It isn't allowed, or it isn't responding",
                };
                Err(BrowserError::Page(format!("This website can't be reached. {reason}")))
            }
            Some(problem) => Err(BrowserError::Page(format!("The page can't be opened: {problem}"))),
            None => Ok(()),
        }
    }

    /// Loads the page in front once more, with everything that belongs to it. Its numbers stay, as long as they mean the
    /// same.
    pub async fn reload(&mut self) -> Result<()> {
        let front = self.front()?.clone();
        // The old page stays until the new one is there, and nobody may take it for that one.
        let _ = self.ask(&front, "__hub.leaves = true").await;
        self.connection.call(Some(&front.session), "Page.reload", json!({ "ignoreCache": true })).await?;
        self.is_anew = true;
        Ok(())
    }

    /// Everything a person would see right now, as a JPEG. 85 is a good `quality`, and less makes it smaller.
    pub async fn picture(&self, quality: u8) -> Result<Vec<u8>> {
        self.check_private()?;
        if let Some(host) = self.strange_host().await? {
            return Err(BrowserError::Page(format!("The page is on {host} now")));
        }
        let session = self.front()?.session.clone();
        for page in self.pages.last().into_iter().chain(&self.frames) {
            let _ = self.ask(page, "__hub.cover()").await;
        }
        let how = json!({ "format": "jpeg", "quality": quality, "optimizeForSpeed": true });
        let _fitted = self.shown.fitted.lock().await;
        let taken = self.connection.call(Some(&session), "Page.captureScreenshot", how).await?;
        let picture = STANDARD.decode(taken["data"].as_str().unwrap_or_default());
        picture.map_err(|error| BrowserError::Protocol(error.to_string()))
    }

    /// Does the steps one after another and stops at the first that does not work.
    pub async fn act(&mut self, steps: &[Step]) -> Result<()> {
        self.act_with(steps, &mut Alone).await
    }

    /// The same with somebody who sees each step before it happens and can stop it.
    pub async fn act_with(&mut self, steps: &[Step], along: &mut impl Along) -> Result<()> {
        self.check_private()?;
        self.planned = None;
        if self.is_anew && !steps.is_empty() {
            let before = std::mem::take(&mut self.text);
            self.rest().await?;
            self.read().await?;
            let is_other = |number: u32| name_of(&before, number) != name_of(&self.text, number);
            if steps.iter().filter_map(number_in).any(is_other) {
                let problem = "The page has changed, so the numbers have changed too";
                return Err(BrowserError::Page(problem.into()));
            }
        }
        for (number, step) in steps.iter().enumerate() {
            if let Err(error) = self.step_with(number, step, along).await {
                let BrowserError::Page(problem) = error else { return Err(error) };
                let done = match number {
                    0 => String::new(),
                    1 => " The step before it is done".into(),
                    _ => format!(" The {number} steps before it are done"),
                };
                return Err(BrowserError::Page(format!("Step {}: {problem}.{done}", number + 1)));
            }
        }
        Ok(())
    }

    async fn step_with(&mut self, number: usize, step: &Step, along: &mut impl Along) -> Result<()> {
        if !matches!(step, Step::Back | Step::Wait(_))
            && let Some(host) = self.strange_host().await?
        {
            return Err(BrowserError::Page(format!("The page is on {host} now, where only the person can go on")));
        }
        let deed = self.deed(number, step).await?;
        along.before(&deed).await?;
        self.step(step).await?;
        self.rest().await?;
        self.follow_new_pages(true).await?;
        along.after(&deed, self).await;
        Ok(())
    }

    /// What a step would do on the page as it is now.
    async fn deed(&self, number: usize, step: &Step) -> Result<Deed> {
        let target = match step {
            Step::Press(_) => self.ask(self.front()?, "__hub.about_focused()").await?,
            _ => match number_in(step) {
                Some(number) => {
                    let (page, number) = self.owner(number)?;
                    self.ask(&page, &format!("__hub.about({number})")).await?
                }
                None => Value::Null,
            },
        };
        let target: Option<Used> =
            serde_json::from_value(target).map_err(|error| BrowserError::Protocol(error.to_string()))?;
        Ok(Deed { number, address: self.address().await?.into(), step: step.clone(), target })
    }

    /// What this step would do, for somebody who has to allow it. The page stays open for them for a long time, and this
    /// stays the same until something is done with the page.
    pub async fn plan(&mut self, step: &Step) -> Result<Plan> {
        self.check_private()?;
        if let Some(plan) = self.planned.as_ref().filter(|plan| plan.deed.step == *step) {
            return Ok(plan.clone());
        }
        if let Some(host) = self.strange_host().await? {
            return Err(BrowserError::Page(format!("The page is on {host} now, where only the person can go on")));
        }
        let plan = self.plan_now(step).await?;
        self.planned = Some(plan.clone());
        Ok(plan)
    }

    async fn plan_now(&self, step: &Step) -> Result<Plan> {
        let deed = self.deed(0, step).await?;
        let (page, number) = match number_in(step) {
            Some(number) => self.owner(number).map(|(page, number)| (page, json!(number)))?,
            None => (self.front()?.clone(), Value::Null),
        };
        let around = self.ask(&page, &format!("__hub.around({number})")).await?;
        Ok(Plan { deed, around: around.as_str().unwrap_or_default().to_owned() })
    }

    /// Does the step that was planned last, which somebody has allowed by now. Nothing happens if the page would do
    /// something else than what they saw. Only here, questions that pop up where somebody is signed in are answered with
    /// OK.
    pub async fn act_as_planned(&mut self, along: &mut impl Along) -> Result<()> {
        self.check_private()?;
        let gone = || BrowserError::Page("The page isn't open any more. Open it again and ask once more".into());
        let plan = self.planned.take().ok_or_else(gone)?;
        if !self.plan_now(&plan.deed.step).await.is_ok_and(|now| plan.is_still(&now)) {
            let problem = "The page has changed since the person allowed this, so nothing was done. Look at it again";
            return Err(BrowserError::Page(problem.into()));
        }
        let before = self.shown.says_yes.swap(true, Ordering::Relaxed);
        let result = self.act_with(std::slice::from_ref(&plan.deed.step), along).await;
        self.shown.says_yes.store(before, Ordering::Relaxed);
        result
    }

    /// Nobody is asked about it any more.
    pub(crate) fn drop_plan(&mut self) {
        self.planned = None;
    }

    /// Somebody may still say yes to what is planned here.
    pub(crate) fn has_plan(&self) -> bool {
        self.planned.is_some()
    }

    async fn step(&mut self, step: &Step) -> Result<()> {
        match step {
            Step::Click(number) => {
                let (page, number) = self.owner(*number)?;
                let spot = self.ask(&page, &format!("__hub.target({number})")).await?;
                let (x, y) = (spot["x"].clone(), spot["y"].clone());
                if self.is_watched() && *self.shown.front.borrow() == page.session {
                    let at = (x.as_f64().unwrap_or(0.) as f32, y.as_f64().unwrap_or(0.) as f32);
                    let _ = self.shown.sights.send(Sight::Pointer(at));
                    // So that people can follow it with their eyes.
                    tokio::time::sleep(Duration::from_millis(320)).await;
                }
                click(&self.connection, &page.session, (&x, &y)).await?;
            }
            Step::Type { into, text, enter } => {
                let (page, number) = self.owner(*into)?;
                // Whoever makes a page that asks for a password has to try it. Everywhere else they are for people.
                let is_mine = self.reach().this_computer == ThisComputer::Everything
                    && self.address().await?.host_str().is_some_and(is_this_computer);
                let is_open = self.ask(&page, &format!("__hub.focus({number}, {}, {is_mine})", json!(text))).await?;
                if is_open == false {
                    // It says so already.
                } else if text.is_empty() {
                    self.key(&page, "Delete").await?;
                } else {
                    self.connection.call(Some(&page.session), "Input.insertText", json!({ "text": text })).await?;
                }
                if *enter {
                    self.key(&page, "Enter").await?;
                }
            }
            Step::Choose { from, option } => {
                let (page, number) = self.owner(*from)?;
                self.ask(&page, &format!("__hub.choose({number}, {})", json!(option))).await?;
            }
            Step::Press(key) => {
                let page = self.front()?.clone();
                self.key(&page, key).await?;
            }
            Step::Scroll(way) => {
                let page = self.front()?.clone();
                self.ask(&page, &format!("__hub.scroll({})", json!(way))).await?;
            }
            Step::Back => self.back().await?,
            Step::Wait(seconds) => tokio::time::sleep(Duration::from_secs_f32(seconds.clamp(0., 20.))).await,
        }
        Ok(())
    }

    async fn back(&mut self) -> Result<()> {
        let session = self.front()?.session.clone();
        let history = self.connection.call(Some(&session), "Page.getNavigationHistory", json!({})).await?;
        let now = history["currentIndex"].as_u64().unwrap_or(0);
        // The very first one is the empty page everything starts with.
        let before = now.checked_sub(1).and_then(|before| history["entries"].get(usize::try_from(before).ok()?));
        let before = before.filter(|entry| entry["url"] != "about:blank");
        match before {
            Some(entry) => {
                let to = json!({ "entryId": entry["id"] });
                self.connection.call(Some(&session), "Page.navigateToHistoryEntry", to).await?;
            }
            None if self.pages.len() > 1 => {
                if let Some(page) = self.pages.pop() {
                    self.connection.call(None, "Target.closeTarget", json!({ "targetId": page.target })).await?;
                }
                self.shown.front.send_replace(self.front()?.session.clone());
            }
            None => return Err(BrowserError::Page("There is no previous page".into())),
        }
        Ok(())
    }

    async fn key(&self, page: &Page, name: &str) -> Result<()> {
        let key = Key::read(name).ok_or_else(|| {
            let known = "Enter, Escape, Tab, Space, Backspace, Delete, Home, End, PageUp, PageDown, the arrows such as \
                         ArrowUp, single letters and digits, and all of them with Control+, Shift+ or Alt+ before them";
            BrowserError::Page(format!("There is no key called {name}. There are {known}"))
        })?;
        for press in [Press::Down, Press::Up] {
            self.connection.call(Some(&page.session), "Input.dispatchKeyEvent", key.event(press)).await?;
        }
        Ok(())
    }

    /// Whose number this is, and what it is called there.
    fn owner(&self, number: u32) -> Result<(Page, u32)> {
        let page = match number / FRAME {
            0 => self.pages.last(),
            frame => self.frames.get(frame as usize - 1),
        };
        let page = page.ok_or_else(|| BrowserError::Page(format!("There is no element with the number {number}")))?;
        Ok((page.clone(), number % FRAME))
    }

    /// Runs a piece of our script in the page.
    async fn ask(&self, page: &Page, code: &str) -> Result<Value> {
        ask(&self.connection, &page.session, code).await
    }

    /// Waits until the page in front has loaded and nothing moves any more.
    async fn rest(&self) -> Result<()> {
        let page = self.front()?.clone();
        let load = async {
            // What somebody clicked may only just begin to load.
            tokio::time::sleep(Duration::from_millis(80)).await;
            loop {
                match self.ask(&page, &format!("__hub.settle({QUIET}, {LONGEST_REST})")).await {
                    Ok(rests) if rests != false => return Ok(()),
                    Ok(_) => tokio::time::sleep(Duration::from_millis(30)).await,
                    // The page went away while we waited, because another one takes its place.
                    Err(BrowserError::Protocol(_)) => tokio::time::sleep(Duration::from_millis(120)).await,
                    Err(error) => return Err(error),
                }
            }
        };
        match tokio::time::timeout(LONGEST_LOAD, load).await {
            Ok(result) => result,
            Err(_) => {
                self.news.lock().await.notes.push("The page is still loading.".into());
                Ok(())
            }
        }
    }

    /// The pages or frames that belong to this conversation.
    async fn targets(&self, kind: &str) -> Result<Vec<Target>> {
        let mut all = self.connection.call(None, "Target.getTargets", json!({ "filter": [{}] })).await?;
        let all: Vec<Target> = serde_json::from_value(all["targetInfos"].take())
            .map_err(|error| BrowserError::Protocol(error.to_string()))?;
        let mut mine: Vec<Target> = all.into_iter().filter(|target| target.kind == kind).collect();
        match &self.context {
            Some(context) => mine.retain(|target| target.context == *context),
            // Frames are found by the page they are in.
            None if kind == "page" => {
                let mut known: HashSet<String> = self.pages.iter().map(|page| page.target.clone()).collect();
                // One page can have opened another, which has opened a third.
                while let Some(new) =
                    mine.iter().find(|target| known.contains(&target.opener) && !known.contains(&target.id))
                {
                    known.insert(new.id.clone());
                }
                mine.retain(|target| known.contains(&target.id));
            }
            None => {}
        }
        Ok(mine)
    }

    /// The frames of the page in front that come from other websites, also those inside of others.
    async fn frames_in_front(&self) -> Result<Vec<Target>> {
        let front = self.front()?;
        let tree = self.connection.call(Some(&front.session), "Page.getFrameTree", json!({})).await?;
        let mut known = HashSet::new();
        note_frames(&tree["frameTree"], &mut known);
        let mut all = self.targets("iframe").await?;
        let mut mine = Vec::new();
        while let Some(at) = all.iter().position(|frame| known.contains(&frame.parent)) {
            let frame = all.remove(at);
            known.insert(frame.id.clone());
            mine.push(frame);
        }
        Ok(mine)
    }

    /// Where an address leads now that somebody has signed in, if that is another website. Many companies have several and
    /// send people from one to the other. One that still wants somebody to sign in is none of them.
    pub async fn leads_to(&mut self, address: &str) -> Result<Option<String>> {
        self.go_to(address).await?;
        self.rest().await?;
        let now = self.address().await?;
        let Some(site) = hub_sites::site(now.as_str()).filter(|_| !self.may_use(now.as_str())) else { return Ok(None) };
        let asks = self.ask(self.front()?, "!!document.querySelector('input[type=password]')").await?;
        Ok(Some(site).filter(|_| asks == false && !is_to_sign_in(&now)))
    }

    /// Whether somebody has to sign in before there is anything for them here. `way` is how they did it before.
    pub async fn asks_to_sign_in(&mut self, way: Option<&WayIn>) -> Result<bool> {
        self.rest().await?;
        let is_elsewhere = async |tab: &Self| Ok::<_, BrowserError>(tab.strange_host().await?.is_some());
        // Some send people on only after they have looked at who they are.
        if !is_elsewhere(self).await? {
            tokio::time::sleep(Duration::from_millis(400)).await;
            self.rest().await?;
        }
        if is_elsewhere(self).await? {
            return Ok(true);
        }
        way_in::is_on(&self.connection, &self.front()?.session, way).await
    }

    /// If it `rests`, a new page is ready afterwards.
    async fn follow_new_pages(&mut self, rests: bool) -> Result<()> {
        let there = self.targets("page").await?;
        self.pages.retain(|page| there.iter().any(|target| target.id == page.target));
        if let Some(page) = self.pages.last() {
            self.shown.front.send_if_modified(|front| {
                let is_another = *front != page.session;
                front.clone_from(&page.session);
                is_another
            });
        }
        for target in there {
            if !self.pages.iter().any(|page| page.target == target.id) {
                self.bring(&target.id).await?;
                self.news
                    .lock()
                    .await
                    .notes
                    .push("This opened in a new page. Go back to return to the previous one.".into());
                if rests {
                    self.rest().await?;
                }
            }
        }
        if self.pages.is_empty() { Err(BrowserError::Gone) } else { Ok(()) }
    }

    /// Brings a page to the front that the person has just opened from this one, such as the window of a sign-in.
    pub(crate) async fn follow(&mut self) -> Result<()> {
        let there = self.targets("page").await?;
        if there.len() != self.pages.len()
            || !self.pages.iter().all(|page| there.iter().any(|target| target.id == page.target))
        {
            self.follow_new_pages(false).await?;
        }
        Ok(())
    }

    /// The page in front as text, once it is ready.
    pub async fn look(&mut self) -> Result<Seen> {
        self.check_private()?;
        // Nobody else does it when a person has chosen another size and does not look any more.
        if let Err(BrowserError::Protocol(_)) = self.fit().await {
            // Another page is just about to take its place.
            self.rest().await?;
            self.fit().await?;
        }
        self.rest().await?;
        if let Some(host) = self.strange_host().await? {
            self.is_anew = true;
            let note =
                format!("The page led to {host}. You can't read or use it here. The person can go on, or go back");
            return Ok(Seen { address: format!("https://{host}/"), notes: vec![note], ..Seen::default() });
        }
        let mut seen = self.read().await?;
        let mut news = self.news.lock().await;
        seen.notes = std::mem::take(&mut news.notes);
        for host in self.gate.take_refused() {
            if !news.refused.contains(&host) {
                news.refused.push(host);
            }
        }
        let refused = news.take_missed();
        if !refused.is_empty() {
            seen.notes
                .push(format!("The page tried to load something from {}, which isn't allowed.", refused.join(", ")));
        }
        let lines = std::mem::take(&mut news.console).into_iter();
        seen.console =
            lines.map(|(line, times)| if times > 1 { format!("{line} ({times} times)") } else { line }).collect();
        Ok(seen)
    }

    /// Reads the page and the frames in it, and gives numbers to what can be used there.
    async fn read(&mut self) -> Result<Seen> {
        let front = self.front()?.clone();
        let mut seen: Seen = serde_json::from_value(self.ask(&front, "__hub.read()").await?)
            .map_err(|error| BrowserError::Protocol(error.to_string()))?;
        let mut sessions: HashMap<String, Page> =
            self.frames.drain(..).map(|frame| (frame.target.clone(), frame)).collect();
        if !self.may_use(&seen.address) && !seen.address.starts_with("about:") {
            // It has just gone somewhere else.
            return Ok(Seen { address: seen.address, ..Seen::default() });
        }
        for target in self.frames_in_front().await? {
            if self.frames.len() == MOST_FRAMES {
                break;
            }
            // Advertisements, for example, could tell the AI to do something with the sign-in.
            if !self.may_use(&target.url) {
                continue;
            }
            let frame = match sessions.remove(&target.id) {
                Some(frame) => frame,
                None => match self.attach(&target.id).await {
                    Ok(frame) => frame,
                    Err(_) => continue, // It is gone already.
                },
            };
            let inside = self.ask(&frame, "__hub.read()").await;
            let text = inside.ok().and_then(|inside| inside["text"].as_str().map(str::to_owned)).unwrap_or_default();
            if text.is_empty() {
                continue;
            }
            self.frames.push(frame);
            let host =
                Url::parse(&target.url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
            let text = moved(&text, u32::try_from(self.frames.len()).unwrap_or(1) * FRAME);
            seen.text.push_str(&format!("\n\nIn a frame from {host}:\n{text}"));
        }
        self.text.clone_from(&seen.text);
        self.is_anew = false;
        Ok(seen)
    }
}

/// Runs a piece of our script in a page.
pub(crate) async fn ask(connection: &Connection, session: &str, code: &str) -> Result<Value> {
    let session = Some(session);
    let tree = connection.call(session, "Page.getFrameTree", json!({})).await?;
    let world = json!({ "frameId": tree["frameTree"]["frame"]["id"], "worldName": "hub" });
    // The same name leads to the same world as long as the page stays.
    let world = connection.call(session, "Page.createIsolatedWorld", world).await?;
    let run = json!({
        "expression": format!("{SCRIPT}\n{code}"), "contextId": world["executionContextId"],
        "awaitPromise": true, "returnByValue": true,
    });
    let mut answer = connection.call(session, "Runtime.evaluate", run).await?;
    if let Some(problem) = answer.get("exceptionDetails") {
        let text = problem["exception"]["description"].as_str().or(problem["text"].as_str()).unwrap_or_default();
        let text = text.lines().next().unwrap_or_default();
        return Err(BrowserError::Page(text.strip_prefix("Error: ").unwrap_or(text).to_owned()));
    }
    Ok(answer["result"]["value"].take())
}

/// Presses the main button of the mouse once.
pub(crate) async fn click(connection: &Connection, session: &str, (x, y): (&Value, &Value)) -> Result<()> {
    for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
        let button = if kind == "mouseMoved" { "none" } else { "left" };
        let clicks = i32::from(kind != "mouseMoved");
        let event = json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks });
        connection.call(Some(session), "Input.dispatchMouseEvent", event).await?;
    }
    Ok(())
}

/// Whether an address looks like one where people sign in, or say who may use their account.
fn is_to_sign_in(address: &Url) -> bool {
    const WORDS: &[&str] = &[
        "login",
        "logon",
        "signin",
        "signon",
        "auth",
        "oauth",
        "oauth2",
        "authorize",
        "sso",
        "saml",
        "idp",
        "id",
        "identity",
        "account",
        "accounts",
        "session",
        "sessions",
        "consent",
        "challenge",
    ];
    let text = format!("{}{}", address.host_str().unwrap_or_default(), address.path()).to_ascii_lowercase();
    // `sign-in` and `sign_in` are the same.
    let text = text.replace(['-', '_'], "");
    text.split(['.', '/']).any(|part| WORDS.contains(&part))
}

/// The number that a step is about.
fn number_in(step: &Step) -> Option<u32> {
    match step {
        Step::Click(number) | Step::Type { into: number, .. } | Step::Choose { from: number, .. } => Some(*number),
        Step::Press(_) | Step::Scroll(_) | Step::Back | Step::Wait(_) => None,
    }
}

/// What has this number in the text of a page, without what is written in it.
fn name_of(text: &str, number: u32) -> Option<&str> {
    let begins = format!("[{number}");
    let (_, rest) = text.match_indices(&begins).map(|(at, _)| text.split_at(at + begins.len())).find(|(_, rest)| {
        // Not the first digits of another one.
        rest.starts_with([':', ' '])
    })?;
    let ends = [rest.find(']'), rest.find(" = \"")].into_iter().flatten().min()?;
    Some(&rest[..ends])
}

/// Adds `by` to every number, so that no two on one page are the same.
fn moved(text: &str, by: u32) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        let (before, after) = rest.split_at(at + 1);
        out.push_str(before);
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        match after[..digits].parse::<u32>() {
            Ok(number) if after[digits..].starts_with([':', ' ']) => out.push_str(&(number + by).to_string()),
            _ => out.push_str(&after[..digits]),
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

/// Hears what the pages of one tab have to say.
async fn listen(connection: Connection, news: Arc<Mutex<News>>, shown: Arc<Shown>) {
    let mut events = connection.events();
    loop {
        let event = match events.recv().await {
            Ok(event) if event.method == GONE => return,
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let is_message = event.method == "Page.javascriptDialogOpening";
        let line = if is_message { None } else { console_line(&event) };
        if !is_message && line.is_none() {
            continue;
        }
        let mut news = news.lock().await;
        if !event.session.as_ref().is_some_and(|session| news.sessions.contains(session)) {
            continue;
        }
        if let Some(line) = line {
            news.say(line);
            continue;
        }
        let text = event.params["message"].as_str().unwrap_or_default();
        let is_question = matches!(event.params["type"].as_str(), Some("confirm" | "prompt"));
        // Where somebody is signed in, nobody but they agree to something.
        let is_fine =
            !is_question || shown.says_yes.load(Ordering::Relaxed) || shown.is_private.load(Ordering::Relaxed);
        if !shown.is_private.load(Ordering::Relaxed) {
            news.notes.push(format!(
                "A message popped up: “{text}”{}",
                match (is_question, is_fine) {
                    (false, _) => "",
                    (true, true) => ", and it was answered with OK",
                    (true, false) => ", and it was answered with Cancel, because the person has to allow it",
                }
            ));
        }
        drop(news);
        // A page that shows a message stands still until somebody presses a button.
        let accept = json!({ "accept": is_fine });
        let _ = connection.call(event.session.as_deref(), "Page.handleJavaScriptDialog", accept).await;
    }
}

/// What a page writes for whoever makes it, such as `error: x is not defined (party.js:12)`.
fn console_line(event: &Event) -> Option<String> {
    let place = |address: &Value, line: &Value| {
        let address = address.as_str().filter(|address| !address.is_empty())?;
        let file = address.split(['?', '#']).next()?.rsplit('/').next().filter(|file| !file.is_empty());
        Some(format!(" ({}:{})", file.unwrap_or(address), line.as_u64()? + 1))
    };
    let (kind, text, place) = match event.method.as_str() {
        "Runtime.consoleAPICalled" => {
            let said = event.params["args"].as_array()?.iter().map(|value| match &value["value"] {
                Value::String(text) => text.clone(),
                Value::Null => value["description"].as_str().or(value["type"].as_str()).unwrap_or_default().to_owned(),
                other => other.to_string(),
            });
            let text = said.collect::<Vec<_>>().join(" ");
            let from = &event.params["stackTrace"]["callFrames"][0];
            (event.params["type"].as_str()?, text, place(&from["url"], &from["lineNumber"]))
        }
        "Runtime.exceptionThrown" => {
            let problem = &event.params["exceptionDetails"];
            let text = problem["exception"]["description"].as_str().or(problem["text"].as_str())?.to_owned();
            // The rest says where it was called from, in programs that somebody else wrote.
            let text = text.lines().take(4).collect::<Vec<_>>().join("\n");
            ("error", text, place(&problem["url"], &problem["lineNumber"]))
        }
        "Log.entryAdded" => {
            let entry = &event.params["entry"];
            let address = entry["url"].as_str().unwrap_or_default();
            // Browsers ask every website for one, and hardly any beginning has it.
            if address.ends_with("/favicon.ico") || !matches!(entry["level"].as_str(), Some("error" | "warning")) {
                return None;
            }
            (entry["level"].as_str()?, format!("{} {address}", entry["text"].as_str()?), None)
        }
        _ => return None,
    };
    const LONGEST: usize = 600;
    let text = if text.chars().count() > LONGEST { text.chars().take(LONGEST).chain(['…']).collect() } else { text };
    Some(format!("{kind}: {text}{}", place.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_frames_are_their_own() {
        assert_eq!(moved("a [1: x] [12 field: y] [see 3] [7]", 10_000), "a [10001: x] [10012 field: y] [see 3] [7]");
    }
}
