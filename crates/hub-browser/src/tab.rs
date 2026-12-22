//! What one conversation looks at.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{sync::Mutex, task::JoinHandle};
use url::Url;

use crate::{BrowserError, Result, cdp::Connection};

const SCRIPT: &str = include_str!("page.js");
/// A page counts as finished when nothing on it has moved for this long.
const QUIET: u32 = 350;
const LONGEST_REST: u32 = 6000;
const LONGEST_LOAD: Duration = Duration::from_secs(25);

/// One thing to do on a page. The numbers are the ones in the text of the page.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Click(u32),
    /// Replaces what the field says. `enter` presses Enter afterwards.
    Type {
        into: u32,
        text: String,
        #[serde(default)]
        enter: bool,
    },
    Choose {
        from: u32,
        option: String,
    },
    /// Such as Enter, Escape, Tab, ArrowDown.
    Press(String),
    Scroll(Way),
    /// To the page before.
    Back,
    /// Seconds, for pages that take a while without showing it.
    Wait(f32),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Down,
    Up,
    End,
}

/// A page as text.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Seen {
    pub title: String,
    pub address: String,
    pub text: String,
    /// What happened that cannot be seen on the page, such as a message that popped up.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One page, and the frames in it that come from other websites. The browser treats those as pages of their own.
#[derive(Clone)]
struct Page {
    target: String,
    session: String,
}

pub struct Tab {
    connection: Connection,
    pub(crate) context: String,
    /// The last one is in front. Links can open new ones.
    pages: Vec<Page>,
    /// Frames with something in them, in the order they were read. Their numbers begin at [`FRAME`] times their place.
    frames: Vec<Page>,
    news: Arc<Mutex<News>>,
    listener: JoinHandle<()>,
}

/// What happened that the page itself does not show.
#[derive(Default)]
struct News {
    notes: Vec<String>,
    /// The pages it is about, because every tab hears of everything in the browser.
    sessions: HashSet<String>,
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
    pub(crate) async fn open(connection: Connection) -> Result<Self> {
        let made = connection.call(None, "Target.createBrowserContext", json!({ "disposeOnDetach": true })).await?;
        let context = made["browserContextId"].as_str().unwrap_or_default().to_owned();
        let deny = json!({ "behavior": "deny", "browserContextId": context });
        connection.call(None, "Browser.setDownloadBehavior", deny).await?;
        let news = Arc::<Mutex<News>>::default();
        let listener = tokio::spawn(answer_messages(connection.clone(), news.clone()));
        let mut tab = Self { connection, context, pages: vec![], frames: vec![], news, listener };
        let blank = json!({ "url": "about:blank", "browserContextId": tab.context, "width": 1280, "height": 900 });
        let made = tab.connection.call(None, "Target.createTarget", blank).await?;
        let page = tab.attach(made["targetId"].as_str().unwrap_or_default()).await?;
        tab.pages.push(page);
        Ok(tab)
    }

    async fn attach(&self, target: &str) -> Result<Page> {
        let attach = json!({ "targetId": target, "flatten": true });
        let attached = self.connection.call(None, "Target.attachToTarget", attach).await?;
        let page = Page { target: target.into(), session: attached["sessionId"].as_str().unwrap_or_default().into() };
        self.news.lock().await.sessions.insert(page.session.clone());
        self.connection.call(Some(&page.session), "Page.enable", json!({})).await?;
        Ok(page)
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
        let url = Url::parse(address).map_err(|_| BrowserError::Page(format!("{address} is not a web address")))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(BrowserError::Page("Only web pages can be opened".into()));
        }
        let session = self.front()?.session.clone();
        let went = self.connection.call(Some(&session), "Page.navigate", json!({ "url": url.as_str() })).await?;
        match went["errorText"].as_str() {
            Some("net::ERR_ABORTED") => {
                Err(BrowserError::Page("This is a file to download and not a page. Try web_fetch".into()))
            }
            Some("net::ERR_TUNNEL_CONNECTION_FAILED" | "net::ERR_PROXY_CONNECTION_FAILED") => {
                Err(BrowserError::Page("This website cannot be reached. Only the public internet can be opened".into()))
            }
            Some(problem) => Err(BrowserError::Page(format!("The page cannot be opened: {problem}"))),
            None => Ok(()),
        }
    }

    /// Does the steps one after another and stops at the first that does not work.
    pub async fn act(&mut self, steps: &[Step]) -> Result<()> {
        for (number, step) in steps.iter().enumerate() {
            if let Err(error) = self.step(step).await {
                let BrowserError::Page(problem) = error else { return Err(error) };
                let done = match number {
                    0 => String::new(),
                    1 => " The step before it is done".into(),
                    _ => format!(" The {number} steps before it are done"),
                };
                return Err(BrowserError::Page(format!("Step {}: {problem}.{done}", number + 1)));
            }
            self.rest().await?;
            self.follow_new_pages().await?;
        }
        Ok(())
    }

    async fn step(&mut self, step: &Step) -> Result<()> {
        match step {
            Step::Click(number) => {
                let (page, number) = self.owner(*number)?;
                let spot = self.ask(&page, &format!("__hub.target({number})")).await?;
                let (x, y) = (spot["x"].clone(), spot["y"].clone());
                for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
                    let button = if kind == "mouseMoved" { "none" } else { "left" };
                    let clicks = i32::from(kind != "mouseMoved");
                    let event = json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks });
                    self.connection.call(Some(&page.session), "Input.dispatchMouseEvent", event).await?;
                }
            }
            Step::Type { into, text, enter } => {
                let (page, number) = self.owner(*into)?;
                self.ask(&page, &format!("__hub.focus({number})")).await?;
                if text.is_empty() {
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
            }
            None => return Err(BrowserError::Page("There is no page before this one".into())),
        }
        Ok(())
    }

    async fn key(&self, page: &Page, name: &str) -> Result<()> {
        let code = match name {
            "Enter" => 13,
            "Escape" => 27,
            "Tab" => 9,
            "Backspace" => 8,
            "Delete" => 46,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            "PageUp" => 33,
            "PageDown" => 34,
            "Home" => 36,
            "End" => 35,
            " " | "Space" => 32,
            _ => {
                let known = "Enter, Escape, Tab, Space, Backspace, Delete, Home, End, PageUp, PageDown and the arrows";
                return Err(BrowserError::Page(format!("There is no key called {name}. There are {known}")));
            }
        };
        let text = match name {
            "Enter" => "\r",
            " " | "Space" => " ",
            _ => "",
        };
        let key = if name == "Space" { " " } else { name };
        for kind in [if text.is_empty() { "rawKeyDown" } else { "keyDown" }, "keyUp"] {
            let mut event = json!({ "type": kind, "key": key, "code": name, "windowsVirtualKeyCode": code });
            if kind == "keyDown" {
                event["text"] = text.into();
            }
            self.connection.call(Some(&page.session), "Input.dispatchKeyEvent", event).await?;
        }
        Ok(())
    }

    /// Whose number this is, and what it is called there.
    fn owner(&self, number: u32) -> Result<(Page, u32)> {
        let page = match number / FRAME {
            0 => self.pages.last(),
            frame => self.frames.get(frame as usize - 1),
        };
        let page = page.ok_or_else(|| BrowserError::Page(format!("There is no number {number}")))?;
        Ok((page.clone(), number % FRAME))
    }

    /// Runs a piece of our script in the page.
    async fn ask(&self, page: &Page, code: &str) -> Result<Value> {
        let session = Some(page.session.as_str());
        let tree = self.connection.call(session, "Page.getFrameTree", json!({})).await?;
        let world = json!({ "frameId": tree["frameTree"]["frame"]["id"], "worldName": "hub" });
        // The same name leads to the same world as long as the page stays.
        let world = self.connection.call(session, "Page.createIsolatedWorld", world).await?;
        let run = json!({
            "expression": format!("{SCRIPT}\n{code}"), "contextId": world["executionContextId"],
            "awaitPromise": true, "returnByValue": true,
        });
        let mut answer = self.connection.call(session, "Runtime.evaluate", run).await?;
        if let Some(problem) = answer.get("exceptionDetails") {
            let text = problem["exception"]["description"].as_str().or(problem["text"].as_str()).unwrap_or_default();
            let text = text.lines().next().unwrap_or_default();
            return Err(BrowserError::Page(text.strip_prefix("Error: ").unwrap_or(text).to_owned()));
        }
        Ok(answer["result"]["value"].take())
    }

    /// Waits until the page in front has loaded and nothing moves any more.
    async fn rest(&self) -> Result<()> {
        let page = self.front()?.clone();
        let load = async {
            // What somebody clicked may only just begin to load.
            tokio::time::sleep(Duration::from_millis(80)).await;
            loop {
                match self.ask(&page, &format!("__hub.settle({QUIET}, {LONGEST_REST})")).await {
                    Ok(_) => return Ok(()),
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
        Ok(all.into_iter().filter(|target| target.kind == kind && target.context == self.context).collect())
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

    async fn follow_new_pages(&mut self) -> Result<()> {
        let there = self.targets("page").await?;
        self.pages.retain(|page| there.iter().any(|target| target.id == page.target));
        for target in there {
            if !self.pages.iter().any(|page| page.target == target.id) {
                let page = self.attach(&target.id).await?;
                self.pages.push(page);
                self.news
                    .lock()
                    .await
                    .notes
                    .push("This opened as a new page. Going back leads to the one before.".into());
                self.rest().await?;
            }
        }
        if self.pages.is_empty() { Err(BrowserError::Gone) } else { Ok(()) }
    }

    /// The page in front as text, once it is ready.
    pub async fn look(&mut self) -> Result<Seen> {
        self.rest().await?;
        let front = self.front()?.clone();
        let mut seen: Seen = serde_json::from_value(self.ask(&front, "__hub.read()").await?)
            .map_err(|error| BrowserError::Protocol(error.to_string()))?;
        let mut sessions: HashMap<String, Page> =
            self.frames.drain(..).map(|frame| (frame.target.clone(), frame)).collect();
        for target in self.frames_in_front().await? {
            if self.frames.len() == MOST_FRAMES {
                break;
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
        seen.notes = std::mem::take(&mut self.news.lock().await.notes);
        Ok(seen)
    }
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

/// A page that shows a message stands still until somebody presses a button.
async fn answer_messages(connection: Connection, news: Arc<Mutex<News>>) {
    let mut events = connection.events();
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        if event.method == "Page.javascriptDialogOpening" {
            let mut news = news.lock().await;
            if !event.session.as_ref().is_some_and(|session| news.sessions.contains(session)) {
                continue;
            }
            let text = event.params["message"].as_str().unwrap_or_default();
            let is_question = event.params["type"] == "confirm";
            news.notes.push(format!(
                "A message popped up: “{text}”{}",
                if is_question { ", and it was answered with OK" } else { "" }
            ));
            drop(news);
            let accept = json!({ "accept": true });
            let _ = connection.call(event.session.as_deref(), "Page.handleJavaScriptDialog", accept).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_frames_are_their_own() {
        assert_eq!(moved("a [1: x] [12 field: y] [see 3] [7]", 10_000), "a [10001: x] [10012 field: y] [see 3] [7]");
    }
}
