//! Pages the AI opens to see with its own eyes what it made, and which the person sees and uses at the same time.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, RwLock},
};

use hub_browser::{Browsers, Internet, Reach, Size, Tab, View, is_this_computer};
use hub_client::protocol::ai::{
    ComputerResult, Freedom,
    page::{Device, PageUse},
};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use tokio::sync::broadcast;
use url::Url;
use uuid::Uuid;

use crate::{Outcome, lock, pictures, place, site::Sites};

const PART: usize = 20_000;

/// Pages get fonts, libraries and pictures to try things out with from here. Whoever runs these hosts learns which
/// ones are used, but nobody else does, so a page cannot carry anything out this way.
const WELL_KNOWN: &[&str] = &[
    "cdn.jsdelivr.net",
    "unpkg.com",
    "cdnjs.cloudflare.com",
    "esm.sh",
    "cdn.skypack.dev",
    "ajax.googleapis.com",
    "code.jquery.com",
    "cdn.tailwindcss.com",
    "fonts.googleapis.com",
    "fonts.gstatic.com",
    "use.fontawesome.com",
    "images.unsplash.com",
    "picsum.photos",
    "fastly.picsum.photos",
    "placehold.co",
    "tile.openstreetmap.org",
];

/// What stands for itself in the path of an address, besides letters and digits.
const PLAIN: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?').add(b'`');

pub struct Pages {
    browsers: RwLock<Browsers>,
    sites: Sites,
    /// Hosts that somebody has allowed, by conversation.
    allowed: Mutex<HashMap<Uuid, HashSet<String>>>,
    /// What people look at, apart from the pages themselves, because the AI may be using those for a while.
    views: Mutex<HashMap<Uuid, View>>,
    /// A conversation in which the AI has opened a page.
    opened: broadcast::Sender<Uuid>,
}

impl Pages {
    /// `folder` is for what the browser needs while it runs, and is emptied.
    pub fn new(folder: PathBuf) -> Self {
        let here = Reach { this_computer: true, internet: Internet::Only(Vec::new()) };
        Self {
            browsers: RwLock::new(Browsers::new(folder, here)),
            sites: Sites::default(),
            allowed: Mutex::default(),
            views: Mutex::default(),
            opened: broadcast::Sender::new(16),
        }
    }

    /// How many pixels of the screen show one of a page.
    pub fn sharp(&self, scale: f32) {
        let mut browsers = self.browsers.write().unwrap_or_else(PoisonError::into_inner);
        *browsers = browsers.clone().sharp(scale);
    }

    fn browsers(&self) -> Browsers {
        self.browsers.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn opened(&self) -> broadcast::Receiver<Uuid> {
        self.opened.subscribe()
    }

    /// The page of a conversation, if somebody has opened one.
    pub fn view(&self, conversation: Uuid) -> Option<View> {
        lock(&self.views).get(&conversation).cloned()
    }

    async fn tab(&self, conversation: Uuid) -> Result<Arc<tokio::sync::Mutex<Tab>>, String> {
        let browsers = self.browsers();
        if let Some(tab) = browsers.current(conversation).await {
            return Ok(tab);
        }
        let tab = browsers.tab(conversation).await.map_err(|error| error.to_string())?;
        let view = tab.lock().await.view();
        lock(&self.views).insert(conversation, view);
        Ok(tab)
    }

    /// Opens a page for the person: a file of the folder, or an address.
    pub async fn show(&self, conversation: Uuid, folder: &Path, open: &str) -> Result<View, String> {
        let address = self.address(folder, open).await?;
        // They may go wherever they like.
        self.allow(conversation, host(&address));
        let tab = self.tab(conversation).await?;
        let mut tab = tab.lock().await;
        tab.set_reach(self.reach(conversation, Freedom::Ask));
        tab.go_to(&address).await.map_err(|error| error.to_string())?;
        Ok(tab.view())
    }

    /// What to call an address in front of people: a file of the folder by its path.
    pub fn name(&self, address: &str) -> String {
        match self.sites.folder(address) {
            Some((_, path)) if path.is_empty() => "index.html".into(),
            Some((_, path)) => percent_decode_str(&path).decode_utf8_lossy().into_owned(),
            None => address.strip_prefix("http://").unwrap_or(address).trim_end_matches('/').to_owned(),
        }
    }

    pub async fn close(&self, conversation: Uuid) {
        lock(&self.allowed).remove(&conversation);
        lock(&self.views).remove(&conversation);
        self.browsers().close(conversation).await;
    }

    /// Ends the browser, together with everything that is open in it.
    pub async fn stop(&self) {
        self.browsers().stop().await;
    }

    /// Something in the folder is different now, so a page from there is shown anew.
    pub async fn changed(&self, conversation: Uuid, folder: &Path) {
        let Some(tab) = self.browsers().current(conversation).await else { return };
        let mut tab = tab.lock().await;
        let address = tab.address().await.map(|address| address.to_string()).unwrap_or_default();
        if self.sites.folder(&address).is_some_and(|(its, _)| its == folder) {
            let _ = tab.reload().await;
        }
    }

    /// What the AI asks for with `use_page`.
    pub async fn use_page(&self, conversation: Uuid, folder: &Path, freedom: Freedom, input: &PageUse) -> Outcome {
        let wrong = |error: hub_browser::BrowserError| error.to_string();
        let address = match &input.open {
            Some(open) => Some(self.address(folder, open).await?),
            None => None,
        };
        // The hub has asked the person about these.
        for host in input.hosts.iter().cloned().chain(address.as_deref().and_then(|address| host(address))) {
            self.allow(conversation, Some(host));
        }
        let tab = match &address {
            Some(_) => self.tab(conversation).await?,
            None => {
                let tab = self.browsers().current(conversation).await;
                tab.ok_or("No page is open. Say with `open` which one you want")?
            }
        };
        let mut tab = tab.lock().await;
        tab.set_reach(self.reach(conversation, freedom));
        if let Some(device) = input.device {
            tab.view().set_size(size(device));
        }
        if let Some(address) = &address {
            // What is shown should not have to wait for what is still loading.
            let _ = self.opened.send(conversation);
            tab.go_to(address).await.map_err(wrong)?;
        }
        let problem = tab.act(&input.steps).await.err().map(|error| error.to_string());
        self.see(&mut tab, input.part, problem).await
    }

    async fn see(&self, tab: &mut Tab, part: Option<usize>, problem: Option<String>) -> Outcome {
        let seen = tab.look().await.map_err(|error| error.to_string())?;
        let number = part.unwrap_or(1).max(1);
        let parts = seen.text.chars().count().div_ceil(PART).max(1);
        if number > parts {
            return Err(format!("The page has only {parts} parts"));
        }
        let text: String = seen.text.chars().skip((number - 1) * PART).take(PART).collect();
        let is_from_here = self.sites.folder(&seen.address).is_some();
        let place = self.name(&seen.address) + if is_from_here { ", from the folder" } else { "" };
        let mut lines = vec![];
        lines.extend(problem.as_ref().map(|problem| format!("{problem}\nThis is how the page looks now:\n")));
        lines.push(format!("{}\n{place}", if seen.title.is_empty() { "(no title)" } else { &seen.title }));
        lines.extend(seen.notes.iter().map(|note| format!("({note})")));
        if !seen.console.is_empty() {
            lines.push(format!("\nIn the console since you last looked:\n{}", seen.console.join("\n")));
        }
        lines.push(if parts > 1 { format!("\n[Part {number} of {parts}]") } else { String::new() });
        lines.push(if text.is_empty() { "There are no words on the page.".into() } else { text });
        let width = tab.view().size().width;
        let picture = tab.picture().await.map_err(|error| error.to_string()).and_then(|taken| {
            pictures::of_a_page(&taken, width).inspect_err(|error| tracing::warn!("A page cannot be shown: {error}"))
        });
        Ok(ComputerResult {
            output: lines.join("\n"),
            failed: problem.is_some(),
            pictures: picture.into_iter().collect(),
            ..Default::default()
        })
    }

    /// Where something is that the AI or the person wants to see.
    async fn address(&self, folder: &Path, open: &str) -> Result<String, String> {
        let open = open.trim();
        if open.starts_with("http://") || open.starts_with("https://") {
            // What listens everywhere is found here, too.
            return Ok(open.replacen("://0.0.0.0", "://localhost", 1));
        }
        let host = open.split(['/', '?', '#']).next().unwrap_or_default();
        if host.rsplit_once(':').is_some_and(|(host, port)| port.parse::<u16>().is_ok() && is_this_computer(host)) {
            return Ok(format!("http://{open}"));
        }
        let (path, rest) = open.split_at(open.find(['?', '#']).unwrap_or(open.len()));
        let path = path.strip_prefix("file://").unwrap_or(path);
        let (folder, path) = (folder.to_owned(), path.to_owned());
        let find = {
            let folder = folder.clone();
            move || {
                let found = place::inside(&folder, &path)?;
                if !found.exists() {
                    return Err(format!("There is no file {path}"));
                }
                let root = folder.canonicalize().map_err(|error| error.to_string())?;
                Ok(place::name(&root, &found) + if found.is_dir() && found != root { "/" } else { "" })
            }
        };
        let name = tokio::task::spawn_blocking(find).await.map_err(|error| error.to_string())??;
        let site = self.sites.address(&folder).await.map_err(|error| error.to_string())?;
        Ok(format!("{site}{}{rest}", utf8_percent_encode(&name, PLAIN)))
    }

    fn allow(&self, conversation: Uuid, host: Option<String>) {
        lock(&self.allowed).entry(conversation).or_default().extend(host);
    }

    fn reach(&self, conversation: Uuid, freedom: Freedom) -> Reach {
        let internet = match freedom {
            Freedom::Everything => Internet::Everywhere,
            _ => {
                let allowed = lock(&self.allowed).get(&conversation).cloned().unwrap_or_default();
                Internet::Only(WELL_KNOWN.iter().map(|&host| host.to_owned()).chain(allowed).collect())
            }
        };
        Reach { this_computer: true, internet }
    }
}

fn host(address: &str) -> Option<String> {
    Some(Url::parse(address).ok()?.host_str()?.to_owned())
}

pub fn size(device: Device) -> Size {
    match device {
        Device::Computer => Size::default(),
        Device::Phone => Size { width: 390, height: 844, is_phone: true },
    }
}
