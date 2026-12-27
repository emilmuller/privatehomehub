//! The way in to a website: what somebody does there to sign in, so that the hub can do the same the next time.
//!
//! The first time they do all of it themselves, and the page notes the steps, see `way_in.js`. From then on the hub does
//! those steps, and nobody has to go looking for the right button again. What only they know, such as a password or a code,
//! is never noted: there the hub stops, and goes on once they have entered it. What they approve on their phone, they
//! approve on their phone.
//!
//! No AI has a part in this, and none gets to see it. The steps say who somebody is, such as the number they sign in with,
//! so whoever keeps them encrypts them.

use std::{
    sync::{Arc, Weak, atomic::Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use parking_lot::Mutex as Quick;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, broadcast, oneshot},
    task::JoinHandle,
};

use crate::{
    BrowserError, Result,
    cdp::Connection,
    keys::Key,
    passkeys,
    tab::{SCRIPT, Tab},
    view::{Press, Shown, Sight},
};

const NOTES: &str = include_str!("way_in.js");
/// What the page tells the hub with, in a world of ours that the page can't see.
const TELL: &str = "hubTell";
/// How often to look at the page.
const LOOK: Duration = Duration::from_millis(250);
/// People see what happens, and pages have time to get ready for the next step.
const PAUSE: Duration = Duration::from_millis(350);
/// A page that has not moved for this long is done with whatever it does.
const REST: f64 = 700.;
/// After a website has let somebody in, it sends them around a little.
const ARRIVED: f64 = 1500.;
/// A step that isn't there after this time will not come.
const PATIENCE: Duration = Duration::from_millis(2500);
/// For how long nothing is done after somebody has used the page themselves.
const HANDS_OFF: Duration = Duration::from_secs(2);
/// Nobody needs more to sign in.
const MOST_STEPS: usize = 60;
/// A page that goes on by itself, so long after anybody has done something there, has waited for something else.
const WAITED: Duration = Duration::from_secs(4);
/// Where somebody is still known, a page sends them on sooner than this. If it takes longer, they may have been quick to
/// approve it.
const AT_ONCE: Duration = Duration::from_secs(2);
/// So many pages of a website are remembered.
const MOST_PAGES: usize = 12;
/// Something that keeps programs out.
const CHECK: &str = "check";
const PASSKEY: &str = "passkey";
/// What sends nothing off when somebody presses it.
const TICKS: [&str; 3] = ["checkbox", "radio", "switch"];

/// How somebody signs in on a website.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WayIn {
    pub steps: Vec<Turn>,
    /// The pages that wait until they have done something elsewhere, such as in an app or with a link from an email.
    /// Without what comes after `?`.
    #[serde(default)]
    pub waits: Vec<String>,
    /// The pages on which they have been as soon as they were in.
    #[serde(default)]
    pub ends: Vec<String>,
    /// All that the hub has done the last time, if it got in without them.
    #[serde(default)]
    alone: Vec<Turn>,
}

/// What the hub does while somebody signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Helps {
    /// They do it all themselves, and the hub notes how.
    Not,
    /// The steps that it knows. They do the rest.
    Along,
    /// Nobody is there. It does what was enough the last time and nothing else, because the next step could already send a
    /// code or a request to somebody's phone.
    Alone,
}

/// One step of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// The website that the page or the frame is from, such as `login.example.com`. It is only done there.
    pub host: String,
    /// What it is used on, such as `button`, and what stands on that. A `pad` has keys for a password, and a `check` is
    /// there to keep programs out.
    pub kind: String,
    pub name: String,
    /// What the page itself calls it. Can be empty.
    #[serde(default)]
    pub mark: String,
    /// Which one, if several are called the same.
    #[serde(default)]
    pub nth: usize,
    #[serde(flatten)]
    pub does: Does,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "does", content = "value", rename_all = "snake_case")]
pub enum Does {
    Press,
    Enter,
    Fill(String),
    Choose(String),
    /// They enter something here that only they know.
    Theirs,
}

impl Turn {
    fn is_same_place(&self, other: &Self) -> bool {
        let of = |turn: &Self| (turn.host.clone(), turn.kind.clone(), turn.name.clone(), turn.mark.clone(), turn.nth);
        of(self) == of(other)
    }

    fn sends(&self) -> bool {
        matches!(self.does, Does::Press | Does::Enter)
    }

    /// Whether it is the same step, although they may enter something else. Who writes in a field and presses Enter there
    /// does two.
    fn is_same(&self, other: &Self) -> bool {
        self.is_same_place(other) && self.sends() == other.sends()
    }
}

impl WayIn {
    /// Where somebody proves who they are, such as `bankid.no`, if that is not on one of these websites themselves.
    pub fn through(&self, sites: &[String]) -> Vec<String> {
        let mut through = Vec::new();
        let turns = self.steps.iter().filter(|turn| turn.kind != CHECK);
        for site in turns.filter_map(|turn| hub_sites::site(&format!("https://{}", turn.host))) {
            if !sites.contains(&site) && !through.contains(&site) {
                through.push(site);
            }
        }
        through
    }

    /// Whether they have to enter something themselves, such as a password.
    pub fn asks(&self) -> bool {
        self.theirs().next().is_some()
    }

    /// Whether a passkey is all that they need.
    pub fn asks_only_for_passkey(&self) -> bool {
        self.asks() && self.theirs().all(|turn| turn.kind == PASSKEY)
    }

    fn theirs(&self) -> impl Iterator<Item = &Turn> {
        self.steps.iter().filter(|turn| turn.does == Does::Theirs)
    }

    /// Whether the hub can try to get in without them. Never where a page has waited for them before, because many ask for
    /// an approval on a phone as soon as they open, and nobody should get such a request out of nowhere.
    pub fn goes_without_them(&self) -> bool {
        !self.alone.is_empty() && self.waits.is_empty()
    }

    /// What to know after the hub has tried it without them in vain. `waits` is the page that has waited for them.
    #[must_use]
    pub fn needs_them(mut self, waits: Option<&str>) -> Self {
        self.alone.clear();
        self.waits.extend(waits.map(page_of));
        self
    }

    /// What to know from now on, after somebody has signed in this way. `before` is what was known until now.
    fn learned(self, before: Option<&Self>, sites: &[String]) -> Self {
        let Some(before) = before else { return self };
        // The newest ones first. An address that is another one each time doesn't push the others out for long.
        let both = |new: &[String], old: &[String]| {
            let old = old.iter().filter(|page| !new.iter().any(|new| is_same_page(new, page)));
            new.iter().chain(old).take(MOST_PAGES).cloned().collect()
        };
        let (waits, ends) = (both(&self.waits, &before.waits), both(&self.ends, &before.ends));
        // Without any step, they were still signed in, and that says nothing about signing in.
        let alone = if self.steps.is_empty() { before.alone.clone() } else { self.alone.clone() };
        Self { waits, ends, alone, ..self.learned_steps(before, sites) }
    }

    fn learned_steps(self, before: &Self, sites: &[String]) -> Self {
        // They have only looked around, and were signed in already.
        if self.steps.is_empty() || self.asks() < before.asks() && self.through(sites).is_empty() {
            return before.clone();
        }
        // Where they are still known, a website asks for less than it will the next time.
        let mut all = before.steps.iter();
        if self.steps.iter().all(|turn| all.any(|old| old.is_same(turn))) {
            return self.steps.iter().fold(before.clone(), |mut way, turn| {
                way.update(turn);
                way
            });
        }
        let mut way = self;
        for old in &before.steps {
            way.steps.iter_mut().filter(|turn| is_never_the_same(old, turn)).for_each(|turn| turn.does = Does::Theirs);
        }
        way
    }

    fn update(&mut self, turn: &Turn) {
        let Some(old) = self.steps.iter_mut().find(|old| old.is_same(turn)) else { return };
        old.does = if is_never_the_same(old, turn) { Does::Theirs } else { turn.does.clone() };
    }
}

/// Something that is another each time is a code, even if the page does not say so.
fn is_never_the_same(old: &Turn, new: &Turn) -> bool {
    let is_other = match (&old.does, &new.does) {
        (Does::Fill(old), Does::Fill(new)) => old != new,
        (Does::Theirs, Does::Fill(_)) => true,
        _ => false,
    };
    is_other && old.is_same_place(new)
}

/// How far a sign-in is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Progress {
    /// They do it all themselves.
    #[default]
    ByHand,
    /// The hub does the steps that it knows.
    Goes,
    /// They have to go on, usually because only they know what to enter.
    Theirs,
    /// There is nothing to do on the page. It waits for something, such as an approval on a phone.
    Waits,
    /// They are signed in.
    Done,
}

/// What a page tells about a step.
#[derive(Deserialize)]
struct Told {
    step: Turn,
    /// Where it happened, without what comes after `?`.
    address: String,
    /// When they began with it, in milliseconds. Of what they type, a page only tells once they go on, and a frame in it
    /// may be faster.
    #[serde(default)]
    at: f64,
    /// What there is to use on the page, the first time that something is used there.
    things: Option<Vec<(String, String)>>,
    /// It says who they are, or it is a code. Nobody can tell from the page.
    #[serde(default)]
    is_unsure: bool,
}

/// By the same clock as the pages, in milliseconds.
fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.
}

/// A step that somebody has done.
struct Done {
    place: String,
    at: f64,
    turn: Turn,
}

/// What has happened so far.
#[derive(Default)]
struct Log {
    /// In the order in which they were done.
    steps: Vec<Done>,
    waits: Vec<String>,
    /// Where they are now.
    page: String,
    /// They had to do something, on the page or elsewhere.
    needs_them: bool,
}

impl Log {
    fn add(&mut self, told: Told) {
        let Told { mut step, address, at: when, things, is_unsure } = told;
        // People say who they are first, and prove it after that.
        let says_something = |turn: &Turn| matches!(turn.does, Does::Fill(_) | Does::Theirs) && turn.kind != CHECK;
        let mut before = self.steps.iter().filter(|done| done.at <= when);
        let is_first = !before.any(|done| says_something(&done.turn) && !done.turn.is_same(&step));
        if is_unsure && !is_first {
            step.does = Does::Theirs;
        }
        if let Some(things) = things {
            // They are back where they were before, such as after a wrong password. What came of it doesn't matter.
            let is_first = |Done { place, turn, .. }: &Done| {
                *place == address && things.iter().any(|(kind, name)| *kind == turn.kind && *name == turn.name)
            };
            let first = self.steps.iter().position(|done| done.place == address);
            if let Some(at) = first.filter(|at| is_first(&self.steps[*at])) {
                self.steps.truncate(at);
            }
        }
        // The same without another page.
        if !step.sends()
            && let Some(at) = self.steps.iter().position(|done| done.place == address && done.turn.is_same(&step))
        {
            // They only correct it before they send it off. Otherwise they begin there anew.
            if self.steps[at..].iter().all(|done| done.place == address && !done.turn.sends()) {
                self.steps[at].turn = step;
                return;
            }
            self.steps.truncate(at);
        }
        if self.steps.len() < MOST_STEPS {
            let place = self.steps.iter().rposition(|done| done.at <= when).map_or(0, |last| last + 1);
            self.steps.insert(place, Done { place: address, at: when, turn: step });
        }
    }

    /// Without what somebody did after they were in.
    fn way(self, sites: &[String]) -> WayIn {
        let mut steps = self.steps;
        let is_elsewhere =
            |host: &str| hub_sites::site(&format!("https://{host}")).is_none_or(|site| !sites.contains(&site));
        let is_out = |done: &Done| done.turn.does == Does::Theirs || is_elsewhere(&done.turn.host);
        let mut end = self.page;
        if let Some(last) = steps.iter().rposition(is_out) {
            // What sends off the last thing they have entered is on the same page, and a check is in a frame of its own. There
            // can be something in between, such as whether the website should remember them.
            let Done { place, turn, .. } = &steps[last];
            let belongs = |next: &&Done| turn.kind == CHECK || next.place == *place && next.turn.host == turn.host;
            let mut after = steps[last + 1..].iter().take_while(belongs);
            let sent = after.position(|next| next.turn.sends() && !TICKS.contains(&next.turn.kind.as_str()));
            let sent = sent.filter(|_| turn.kind != PASSKEY).map_or(0, |at| at + 1);
            // Where they went on was the first page that they have seen.
            if let Some(next) = steps.split_off(last + 1 + sent).first() {
                end = page_of(&next.place);
            }
        }
        let steps: Vec<_> = steps.into_iter().map(|done| done.turn).collect();
        let mut waits = self.waits;
        // The first page can be slow, and the same one as when they are in.
        waits.retain(|page| !is_same_page(page, &end));
        let ends = if is_elsewhere(&end) { vec![] } else { vec![end] };
        // Whoever has to say who they are is not known there, so something else has shown that it is them.
        let is_known = steps.iter().all(Turn::sends);
        let alone = if is_known && !self.needs_them { steps.clone() } else { vec![] };
        WayIn { steps, waits, ends, alone }
    }
}

/// What a page or a frame has for the steps that are left.
#[derive(Debug, Clone, Default, Deserialize)]
struct Look {
    address: String,
    found: Vec<Option<Found>>,
    /// Whether there is a field for a password or a code, one in which nothing is entered, or one for a password for sure.
    asks: bool,
    #[serde(default)]
    is_open: bool,
    wants_password: bool,
    /// For how long nothing has moved, in milliseconds.
    rests: f64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Found {
    number: u32,
    is_off: bool,
    /// The field says so already.
    is_done: bool,
}

/// Where somebody is on the way that is known, and what comes next.
struct Course {
    way: Vec<Turn>,
    waits: Vec<String>,
    ends: Vec<String>,
    sites: Vec<String>,
    /// The first step that is not done.
    at: usize,
    /// One that is left to them.
    left: Option<usize>,
    /// Since when nothing on the page is the next step.
    lost: Option<Instant>,
}

#[derive(Debug, PartialEq)]
enum Next {
    /// The step with this number, on the page or frame in this place.
    Do {
        step: usize,
        on: usize,
    },
    Nothing(Progress),
    /// The same as before, until it is clearer.
    Unclear,
}

impl Course {
    fn new(way: WayIn, sites: Vec<String>) -> Self {
        Self { way: way.steps, waits: way.waits, ends: way.ends, sites, at: 0, left: None, lost: None }
    }

    fn is_home(&self, address: &str) -> bool {
        hub_sites::site(address).is_some_and(|site| self.sites.contains(&site))
    }

    /// `looks` begins with the page itself, and has the frames after it. `is_used` is whether they use the page themselves.
    fn next(&mut self, looks: &[Look], is_used: bool) -> Next {
        let Some(page) = looks.first() else { return Next::Unclear };
        let place = |step: usize| looks.iter().position(|look| look.found.get(step).is_some_and(Option::is_some));
        let rests = looks.iter().all(|look| look.rests >= REST);
        if let Some(left) = self.left {
            if place(left).is_some() || !rests {
                return Next::Nothing(Progress::Theirs);
            }
            // They have sent it off, too, and maybe entered more than one thing.
            self.left = None;
            self.at = left + 1;
            while self.way.get(self.at).is_some_and(|turn| !turn.sends()) && place(self.at).is_none() {
                self.at += 1;
            }
            self.at += usize::from(self.way.get(self.at).is_some_and(Turn::sends));
        }
        let next = (self.at..self.way.len()).find_map(|step| place(step).map(|on| (step, on)));
        if let Some((step, on)) = next {
            // A page that is not ready yet may still show an earlier one.
            if step > self.at && !rests {
                return Next::Unclear;
            }
            self.lost = None;
            let is_off = looks[on].found[step].is_some_and(|found| found.is_off);
            if is_used || self.way[step].does == Does::Theirs {
                (self.at, self.left) = (step, Some(step));
                return Next::Nothing(Progress::Theirs);
            }
            return if is_off { Next::Unclear } else { Next::Do { step, on } };
        }
        let lost = self.lost.get_or_insert_with(Instant::now).elapsed();
        // Some pages count the seconds and never rest.
        let is_calm = rests || lost > 2 * PATIENCE;
        let asks = looks.iter().any(|look| look.asks);
        if asks {
            return if is_calm { Next::Nothing(Progress::Theirs) } else { Next::Unclear };
        }
        if self.waits.iter().any(|waits| is_same_page(waits, &page.address)) {
            return if is_calm { Next::Nothing(Progress::Waits) } else { Next::Unclear };
        }
        // Nothing that belongs to signing in is there any more.
        if self.is_home(&page.address) && !self.is_known(looks) {
            // Websites can also wait for something on a page of their own.
            let is_end = self.ends.is_empty() || self.ends.iter().any(|end| is_same_page(end, &page.address));
            if is_end || page.rests < ARRIVED {
                return if page.rests >= ARRIVED { Next::Nothing(Progress::Done) } else { Next::Unclear };
            }
        }
        if !is_calm || self.at < self.way.len() && lost < PATIENCE {
            return Next::Unclear;
        }
        let is_open = looks.iter().any(|look| look.is_open);
        Next::Nothing(if is_open { Progress::Theirs } else { Progress::Waits })
    }

    /// Whether any step of the way in is there, also an earlier one.
    fn is_known(&self, looks: &[Look]) -> bool {
        looks.iter().any(|look| look.found.iter().any(Option::is_some))
    }

    fn did(&mut self, step: usize) {
        (self.at, self.lost) = (step + 1, None);
    }
}

/// Where a page is, without what comes after `?`.
fn page_of(address: &str) -> String {
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    address.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').to_owned()
}

/// Whether an address is the one of this page. Many have a number in them that is another each time.
fn is_same_page(page: &str, address: &str) -> bool {
    let address = page_of(address);
    let has_number = |part: &str| part.contains(|sign: char| sign.is_ascii_digit());
    let is_same = |(one, other): (&str, &str)| one == other || has_number(one) && has_number(other);
    page.split('/').count() == address.split('/').count()
        && page.split('/').next() == address.split('/').next()
        && page.split('/').zip(address.split('/')).all(is_same)
}

/// A page or a frame that is listened to.
#[derive(Clone)]
struct Place {
    target: String,
    session: String,
}

/// Goes along while somebody signs in: notes what they do, and does what it knows.
pub(crate) struct Usher {
    log: Arc<Mutex<Log>>,
    task: JoinHandle<()>,
    known: Option<WayIn>,
}

impl Drop for Usher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Usher {
    /// Also returns what says when it hears what they do on the page. Nobody should get to the page before that.
    pub fn begin(
        connection: Connection,
        shown: Arc<Shown>,
        tab: Weak<Mutex<Tab>>,
        known: Option<WayIn>,
        helps: Helps,
    ) -> (Self, oneshot::Receiver<()>) {
        let log = Arc::<Mutex<Log>>::default();
        let known = known.filter(|way| !way.steps.is_empty());
        let way = known.clone().filter(|_| helps != Helps::Not).map(|way| match helps {
            Helps::Alone => WayIn { steps: way.alone.clone(), ..way },
            _ => way,
        });
        let (listens, is_listening) = oneshot::channel();
        let events = connection.events();
        let ears = Ears { connection, shown, log: log.clone(), places: Arc::default() };
        let mut walk = Walk { ears: ears.clone(), tab, page: None, listens: Some(listens) };
        let task = tokio::spawn(async move {
            // A look has to wait while something else uses the tab, and what they do meanwhile counts as well.
            if let Err(error) = tokio::try_join!(ears.hear_all(events), walk.all(way)) {
                tracing::info!("Nobody helps with this sign-in any more: {error}");
                walk.say(Progress::ByHand);
            }
        });
        (Self { log, task, known }, is_listening)
    }

    /// What there is to know from now on, if somebody has signed in by now. `address` is the page that they see.
    pub async fn end(self, address: Option<&str>, sites: &[String]) -> Option<WayIn> {
        // What was done last may still be on its way.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut log = std::mem::take(&mut *self.log.lock().await);
        // They can be faster than the last look at the page. Then nobody knows what the page before was waiting for.
        if let Some(page) = address.map(page_of).filter(|page| *page != log.page) {
            (log.page, log.needs_them) = (page, true);
        }
        let way = log.way(sites);
        let is_empty = way.steps.is_empty() && self.known.is_none();
        (!is_empty).then(|| way.learned(self.known.as_ref(), sites))
    }
}

/// Whether a page is one on which somebody begins to sign in: it has a step of theirs, or asks for a password.
pub(crate) async fn is_on(connection: &Connection, session: &str, way: Option<&WayIn>) -> Result<bool> {
    let steps = serde_json::to_string(way.map_or(&[][..], |way| &way.steps)).unwrap_or_default();
    let look = crate::tab::ask(connection, session, &format!("{NOTES}\n__hub.way.look({steps})")).await?;
    let look: Look = serde_json::from_value(look).map_err(|error| BrowserError::Protocol(error.to_string()))?;
    Ok(look.wants_password || look.found.iter().any(Option::is_some))
}

/// Hears what they do on the page.
#[derive(Clone)]
struct Ears {
    connection: Connection,
    shown: Arc<Shown>,
    log: Arc<Mutex<Log>>,
    places: Arc<Quick<Vec<Place>>>,
}

/// Looks at the page, and does what is known.
struct Walk {
    ears: Ears,
    tab: Weak<Mutex<Tab>>,
    /// The page in front, and since when nobody has done anything there.
    page: Option<(String, Instant)>,
    /// For whoever waits until the page is listened to.
    listens: Option<oneshot::Sender<()>>,
}

impl Ears {
    async fn hear_all(&self, mut events: broadcast::Receiver<crate::cdp::Event>) -> Result<()> {
        loop {
            match events.recv().await {
                Ok(event) if event.method == crate::cdp::GONE => return Err(BrowserError::Gone),
                Ok(event) if event.method == "Runtime.bindingCalled" && event.params["name"] == passkeys::ASKS => {
                    // It may be gone already.
                    let _ = self.ask_for_passkey(&event).await;
                }
                Ok(event) if event.method == "Runtime.bindingCalled" => self.hear(&event).await,
                Err(broadcast::error::RecvError::Closed) => return Err(BrowserError::Gone),
                _ => {}
            }
        }
    }

    async fn hear(&self, event: &crate::cdp::Event) {
        let is_ours = self.places.lock().iter().any(|place| Some(&place.session) == event.session.as_ref());
        if !is_ours || event.params["name"] != TELL {
            return;
        }
        match serde_json::from_str(event.params["payload"].as_str().unwrap_or_default()) {
            Ok(told) => {
                let mut log = self.log.lock().await;
                log.needs_them |= self.shown.is_used(HANDS_OFF);
                log.add(told);
            }
            Err(error) => tracing::warn!("A step of a sign-in can't be read: {error}"),
        }
    }

    /// The page wants a passkey, which somebody has to ask the person for.
    async fn ask_for_passkey(&self, event: &crate::cdp::Event) -> Result<()> {
        let page = self.places.lock().first().cloned().ok_or(BrowserError::Gone)?;
        if event.session.as_ref() != Some(&page.session) || !self.shown.has_passkeys.load(Ordering::Relaxed) {
            return Ok(());
        }
        let context = &event.params["executionContextId"];
        // No page can change what this says.
        let origin = json!({ "expression": "location.origin", "contextId": context, "returnByValue": true });
        let origin = self.connection.call(Some(&page.session), "Runtime.evaluate", origin).await?;
        let origin = origin["result"]["value"].as_str().unwrap_or_default();
        let payload = event.params["payload"].as_str().unwrap_or_default();
        let Some(waiting) = passkeys::read(payload, origin, &page.session, context) else {
            tracing::info!("A page has asked for a passkey of another website");
            return Ok(());
        };
        let host = origin.split_once("://").map_or(origin, |(_, host)| host).to_owned();
        let step = Turn {
            host: host.split(':').next().unwrap_or_default().into(),
            kind: PASSKEY.into(),
            name: String::new(),
            mark: String::new(),
            nth: 0,
            does: Does::Theirs,
        };
        let mut log = self.log.lock().await;
        let address = log.page.clone();
        log.needs_them = true;
        log.add(Told { step, address, at: now(), things: None, is_unsure: false });
        drop(log);
        let ask = waiting.ask.clone();
        *self.shown.waits_for_passkey() = Some(waiting);
        let _ = self.shown.sights.send(Sight::Passkey(ask));
        Ok(())
    }
}

impl Walk {
    async fn all(&mut self, way: Option<WayIn>) -> Result<()> {
        let sites = self.tab()?.lock().await.sites().to_vec();
        let mut course = way.map(|way| Course::new(way, sites));
        self.say(if course.is_some() { Progress::Goes } else { Progress::ByHand });
        self.ears.log.lock().await.needs_them = course.is_none();
        let mut ticks = tokio::time::interval(LOOK);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            match self.look(course.as_mut()).await {
                // One page takes the place of another right now.
                Ok(()) | Err(BrowserError::Protocol(_) | BrowserError::Page(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn tab(&self) -> Result<Arc<Mutex<Tab>>> {
        self.tab.upgrade().ok_or(BrowserError::Gone)
    }

    fn say(&self, progress: Progress) {
        let is_new = self.ears.shown.sign_in.send_if_modified(|now| {
            let is_new = *now != progress;
            *now = progress;
            is_new
        });
        if is_new {
            let _ = self.ears.shown.sights.send(Sight::SignIn(progress));
        }
    }

    async fn look(&mut self, course: Option<&mut Course>) -> Result<()> {
        let targets = {
            let tab = self.tab()?;
            let mut tab = tab.lock().await;
            // Websites open windows to sign in, and close them again.
            tab.follow().await?;
            tab.in_front().await?
        };
        self.listen_to(targets).await;
        let places = self.ears.places.lock().clone();
        if let Some(listens) = self.listens.take_if(|_| !places.is_empty()) {
            let _ = listens.send(());
        }
        let steps = serde_json::to_string(course.as_ref().map_or(&[][..], |course| &course.way)).unwrap_or_default();
        let mut looks = Vec::new();
        for place in &places {
            let look = self.ask(place, &format!("__hub.way.look({steps})")).await;
            match look.and_then(|look| {
                serde_json::from_value::<Look>(look).map_err(|error| BrowserError::Protocol(error.to_string()))
            }) {
                Ok(look) => looks.push(look),
                // Without the page itself there is nothing to go by.
                Err(error) if looks.is_empty() => return Err(error),
                Err(_) => looks.push(Look::default()),
            }
        }
        let Some(page) = looks.first() else { return Ok(()) };
        self.arrives(page_of(&page.address)).await;
        let Some(course) = course else { return Ok(()) };
        if self.ears.shown.waits_for_passkey().is_some() {
            self.say(Progress::Theirs);
            return Ok(());
        }
        match course.next(&looks, self.ears.shown.is_used(HANDS_OFF)) {
            Next::Nothing(progress) => {
                self.ears.log.lock().await.needs_them |= matches!(progress, Progress::Theirs | Progress::Waits);
                self.say(progress);
            }
            Next::Unclear => {}
            Next::Do { step, on } => {
                self.say(Progress::Goes);
                let found = looks[on].found[step];
                if let Some(found) = found
                    && !found.is_done
                {
                    self.act(&course.way[step], &places[on], found.number).await?;
                    self.page.iter_mut().for_each(|(_, since)| *since = Instant::now());
                }
                course.did(step);
            }
        }
        Ok(())
    }

    /// Notes which pages wait for something that they do elsewhere.
    async fn arrives(&mut self, now: String) {
        let Some((page, since)) = &mut self.page else {
            self.ears.log.lock().await.page.clone_from(&now);
            self.page = Some((now, Instant::now()));
            return;
        };
        if self.ears.shown.is_used(since.elapsed()) {
            *since = Instant::now();
        }
        if *page == now {
            return;
        }
        // Nobody waits there any more.
        self.ears.shown.waits_for_passkey().take();
        let mut log = self.ears.log.lock().await;
        let was = std::mem::replace(page, now.clone());
        // With a link from an email, they go on where the page could not.
        let has_waited = self.ears.shown.takes_link() || since.elapsed() > WAITED;
        if has_waited && !was.is_empty() && !log.waits.contains(&was) {
            log.waits.push(was);
        }
        log.needs_them |= has_waited || since.elapsed() > AT_ONCE;
        (log.page, *since) = (now, Instant::now());
    }

    /// Hears what is done on the page in front and in its frames from now on.
    async fn listen_to(&self, targets: Vec<String>) {
        let places = &self.ears.places;
        places.lock().retain(|place| targets.contains(&place.target));
        for target in &targets {
            let is_there = places.lock().iter().any(|place| place.target == *target);
            if !is_there && self.attach(target).await.is_err() {
                places.lock().retain(|place| place.target != *target);
            }
        }
        // The page itself comes first.
        places.lock().sort_by_key(|place| targets.iter().position(|target| *target == place.target));
    }

    async fn attach(&self, target: &str) -> Result<()> {
        let attach = json!({ "targetId": target, "flatten": true });
        let attached = self.ears.connection.call(None, "Target.attachToTarget", attach).await?;
        let session = attached["sessionId"].as_str().unwrap_or_default().to_owned();
        // From the first moment on, something can come from there.
        self.ears.places.lock().push(Place { target: target.into(), session: session.clone() });
        let on = Some(session.as_str());
        self.ears.connection.call(on, "Page.enable", json!({})).await?;
        // Pages can only tell something while this is on.
        self.ears.connection.call(on, "Runtime.enable", json!({})).await?;
        let tell = json!({ "name": TELL, "executionContextName": "hub" });
        self.ears.connection.call(on, "Runtime.addBinding", tell).await?;
        self.ears.connection.call(on, "Runtime.addBinding", json!({ "name": passkeys::ASKS })).await?;
        let notes = json!({
            "source": format!("{SCRIPT}\n{NOTES}\n__hub.way.record({TELL});"), "worldName": "hub", "runImmediately": true,
        });
        self.ears.connection.call(on, "Page.addScriptToEvaluateOnNewDocument", notes).await?;
        Ok(())
    }

    async fn ask(&self, place: &Place, code: &str) -> Result<Value> {
        crate::tab::ask(&self.ears.connection, &place.session, &format!("{NOTES}\n{code}")).await
    }

    async fn act(&self, turn: &Turn, place: &Place, number: u32) -> Result<()> {
        let session = Some(place.session.as_str());
        tokio::time::sleep(PAUSE).await;
        if self.ears.shown.is_used(HANDS_OFF) {
            return Err(BrowserError::Page("They have taken over".into()));
        }
        match &turn.does {
            Does::Press => {
                let spot = self.ask(place, &format!("__hub.target({number})")).await?;
                crate::tab::click(&self.ears.connection, &place.session, (&spot["x"], &spot["y"])).await?;
                // It can have opened a page of its own.
                tokio::time::sleep(PAUSE).await;
                self.tab()?.lock().await.follow().await?;
            }
            Does::Enter => {
                self.ask(place, &format!("__hub.way.focus({number})")).await?;
                let key = Key::read("Enter").ok_or(BrowserError::Gone)?;
                for press in [Press::Down, Press::Up] {
                    self.ears.connection.call(session, "Input.dispatchKeyEvent", key.event(press)).await?;
                }
            }
            Does::Fill(text) => {
                let is_open = self.ask(place, &format!("__hub.focus({number}, {}, true)", json!(text))).await?;
                if is_open != false {
                    self.ears.connection.call(session, "Input.insertText", json!({ "text": text })).await?;
                }
            }
            Does::Choose(option) => {
                self.ask(place, &format!("__hub.choose({number}, {})", json!(option))).await?;
            }
            Does::Theirs => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(host: &str, kind: &str, name: &str, does: Does) -> Turn {
        Turn { host: host.into(), kind: kind.into(), name: name.into(), mark: String::new(), nth: 0, does }
    }

    /// All that they have done, each host with one page.
    fn way() -> WayIn {
        way_with(vec![
            turn("www.health.example", "button", "Log in", Does::Press),
            turn("id.example", "field", "Number", Does::Fill("123".into())),
            turn("id.example", "button", "Next", Does::Press),
            turn("id.example", "field", "Password", Does::Theirs),
            turn("id.example", "button", "Next", Does::Press),
            turn("www.health.example", "link", "Letters", Does::Press),
        ])
    }

    fn way_with(steps: Vec<Turn>) -> WayIn {
        let steps = steps.into_iter().map(|turn| Done { place: turn.host.clone(), at: 0., turn }).collect();
        Log { steps, needs_them: true, ..Log::default() }.way(&sites())
    }

    fn sites() -> Vec<String> {
        vec!["health.example".into()]
    }

    #[test]
    fn the_way_ends_where_they_are_in() {
        let way = way();
        assert_eq!(way.steps.len(), 5);
        assert_eq!((way.through(&sites()), way.asks()), (vec!["id.example".to_owned()], true));
        // Somebody who stays on one website, and has nothing to enter.
        assert_eq!(way_with(vec![turn("www.health.example", "button", "Log in", Does::Press)]).steps.len(), 1);
    }

    #[test]
    fn what_is_new_each_time_is_a_code() {
        let before = way();
        let mut now = before.clone();
        now.steps[1].does = Does::Fill("456".into());
        assert_eq!(now.clone().learned(Some(&before), &sites()).steps[1].does, Does::Theirs);
        // Once it is, it stays one.
        let theirs = now.clone().learned(Some(&before), &sites());
        assert_eq!(now.learned(Some(&theirs), &sites()).steps[1].does, Does::Theirs);
        // A shorter way does not make a longer one forgotten.
        let short = WayIn { steps: vec![before.steps[0].clone()], ..WayIn::default() };
        assert_eq!(short.learned(Some(&before), &sites()), before);
    }

    #[test]
    fn everything_up_to_the_button_belongs_to_it() {
        let host = "www.health.example";
        let all = [
            turn(host, "field", "Email", Does::Fill("a@b.example".into())),
            turn(host, "field", "Password", Does::Theirs),
            turn(host, "checkbox", "Remember me", Does::Press),
            turn(host, "button", "Sign in", Does::Press),
            turn(host, "link", "Letters", Does::Press),
        ];
        assert_eq!(way_with(all.to_vec()).steps, all[..4]);

        // A page only tells what was typed when they go on, and the frame with the check may be faster.
        let check = turn("captcha.example", CHECK, "", Does::Theirs);
        let mut log = Log::default();
        for (step, at) in [(&check, 2.), (&all[0], 1.), (&all[3], 3.)] {
            let (step, address) = (step.clone(), step.host.clone());
            log.add(Told { step, address, at, things: None, is_unsure: false });
        }
        assert_eq!(log.way(&sites()).steps, [all[0].clone(), check.clone(), all[3].clone()]);
        // They can also do the check first.
        let steps = vec![check, all[0].clone(), all[3].clone()];
        assert_eq!(way_with(steps.clone()).steps, steps);
    }

    #[test]
    fn a_detour_is_forgotten() {
        let mut log = Log::default();
        let things = || Some(vec![("button".to_owned(), "By letter".to_owned()), ("button".into(), "By phone".into())]);
        let press = |name: &str| turn("id.example", "button", name, Does::Press);
        log.add(Told {
            step: press("By letter"),
            address: "id.example/ways".into(),
            at: 0.,
            things: things(),
            is_unsure: false,
        });
        log.add(Told {
            step: press("Order"),
            address: "id.example/letter".into(),
            at: 0.,
            things: Some(vec![]),
            is_unsure: false,
        });
        log.add(Told {
            step: press("By phone"),
            address: "id.example/ways".into(),
            at: 0.,
            things: things(),
            is_unsure: false,
        });
        let number = |text: &str| turn("id.example", "field", "Number", Does::Fill(text.into()));
        for text in ["12", "123"] {
            log.add(Told {
                step: number(text),
                address: "id.example/phone".into(),
                at: 0.,
                things: None,
                is_unsure: false,
            });
        }
        let steps: Vec<Turn> = log.steps.into_iter().map(|done| done.turn).collect();
        assert_eq!(steps, [press("By phone"), number("123")]);
    }

    /// A page that has been at rest for long, with these steps on it.
    fn look(address: &str, there: &[usize], asks: bool) -> Look {
        let found = |step| there.contains(&step).then_some(Found { number: 1, is_off: false, is_done: false });
        let found = (0..5).map(found).collect();
        Look { address: address.into(), found, asks, is_open: asks, wants_password: asks, rests: 5000. }
    }

    #[test]
    fn it_stops_where_only_they_can_go_on() {
        let mut course = Course::new(way(), sites());
        let home = "https://www.health.example/";
        assert_eq!(course.next(&[look(home, &[0], false)], false), Next::Do { step: 0, on: 0 });
        course.did(0);
        let id = "https://id.example/";
        assert_eq!(
            course.next(&[look(home, &[], false), look(id, &[1, 2, 4], false)], false),
            Next::Do { step: 1, on: 1 }
        );
        course.did(1);
        assert_eq!(course.next(&[look(id, &[1, 2, 4], false)], false), Next::Do { step: 2, on: 0 });
        course.did(2);
        // The button has the same name, and nobody presses it for them.
        for _ in 0..3 {
            assert_eq!(course.next(&[look(id, &[2, 3, 4], true)], false), Next::Nothing(Progress::Theirs));
        }
        assert_eq!(course.next(&[look(id, &[], false)], false), Next::Nothing(Progress::Waits));
        assert_eq!(course.next(&[look(home, &[0], false)], false), Next::Nothing(Progress::Waits));
        assert_eq!(course.next(&[look(home, &[], false)], false), Next::Nothing(Progress::Done));
    }

    #[test]
    fn whoever_is_still_known_is_done_at_once() {
        let mut course = Course::new(way(), sites());
        assert_eq!(
            course.next(&[look("https://www.health.example/", &[], false)], false),
            Next::Nothing(Progress::Done)
        );
        // The hub holds back as soon as they do something themselves.
        assert_eq!(
            course.next(&[look("https://www.health.example/", &[0], false)], true),
            Next::Nothing(Progress::Theirs)
        );
    }
}
