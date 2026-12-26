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
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, broadcast},
    task::JoinHandle,
};

use crate::{
    BrowserError, Result,
    cdp::Connection,
    keys::Key,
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

/// How somebody signs in on a website.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WayIn {
    pub steps: Vec<Turn>,
}

/// One step of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// The website that the page or the frame is from, such as `login.example.com`. It is only done there.
    pub host: String,
    /// What it is used on, such as `button`, and what stands on that.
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
}

impl WayIn {
    /// Where somebody proves who they are, such as `bankid.no`, if that is not on one of these websites themselves.
    pub fn through(&self, sites: &[String]) -> Vec<String> {
        let mut through = Vec::new();
        for site in self.steps.iter().filter_map(|turn| hub_sites::site(&format!("https://{}", turn.host))) {
            if !sites.contains(&site) && !through.contains(&site) {
                through.push(site);
            }
        }
        through
    }

    /// Whether they have to enter something themselves, such as a password.
    pub fn asks(&self) -> bool {
        self.steps.iter().any(|turn| turn.does == Does::Theirs)
    }

    /// Without what somebody did after they were in.
    fn only_in(mut self, sites: &[String]) -> Self {
        let is_out = |turn: &Turn| {
            turn.does == Does::Theirs
                || hub_sites::site(&format!("https://{}", turn.host)).is_none_or(|site| !sites.contains(&site))
        };
        if let Some(last) = self.steps.iter().rposition(is_out) {
            let sends = self.steps.get(last + 1).is_some_and(|next| next.sends() && next.host == self.steps[last].host);
            self.steps.truncate(last + 1 + usize::from(sends));
        }
        self
    }

    /// What to know from now on, after somebody has signed in this way. `before` is what was known until now.
    fn learned(self, before: Option<&Self>, sites: &[String]) -> Self {
        let Some(before) = before else { return self };
        // They have only looked around, and were signed in already.
        if self.asks() < before.asks() && self.through(sites).is_empty() {
            return before.clone();
        }
        // Where they are still known, a website asks for less than it will the next time.
        let mut all = before.steps.iter();
        if self.steps.iter().all(|turn| all.any(|old| old.is_same_place(turn))) {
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
        let Some(old) = self.steps.iter_mut().find(|old| old.is_same_place(turn)) else { return };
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
    /// What there is to use on the page, the first time that something is used there.
    things: Option<Vec<(String, String)>>,
}

/// The steps so far, and where each of them happened.
#[derive(Default)]
struct Log(Vec<(String, Turn)>);

impl Log {
    fn add(&mut self, told: Told) {
        let Told { step, address, things } = told;
        if let Some(things) = things {
            // They are back where they were before, such as after a wrong password. What came of it doesn't matter.
            let is_first = |(place, turn): &(String, Turn)| {
                *place == address && things.iter().any(|(kind, name)| *kind == turn.kind && *name == turn.name)
            };
            let first = self.0.iter().position(|(place, _)| *place == address);
            if let Some(at) = first.filter(|at| is_first(&self.0[*at])) {
                self.0.truncate(at);
            }
        }
        // The same without another page. Who enters something once more begins there anew.
        if !step.sends()
            && let Some(at) =
                self.0.iter().position(|(place, turn)| *place == address && turn.is_same_place(&step) && !turn.sends())
        {
            self.0.truncate(at);
        }
        if self.0.len() < MOST_STEPS {
            self.0.push((address, step));
        }
    }
}

/// What a page or a frame has for the steps that are left.
#[derive(Debug, Clone, Deserialize)]
struct Look {
    address: String,
    found: Vec<Option<Found>>,
    /// Whether there is a field for a password or a code, or for a password for sure.
    asks: bool,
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
        Self { way: way.steps, sites, at: 0, left: None, lost: None }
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
        let asks = looks.iter().any(|look| look.asks);
        // Nothing that belongs to signing in is there any more.
        if page.rests >= ARRIVED && self.is_home(&page.address) && !asks && !self.is_known(looks) {
            return Next::Nothing(Progress::Done);
        }
        let lost = *self.lost.get_or_insert_with(Instant::now);
        if asks && rests {
            return Next::Nothing(Progress::Theirs);
        }
        if self.at >= self.way.len() || lost.elapsed() > PATIENCE {
            return Next::Nothing(Progress::Waits);
        }
        Next::Unclear
    }

    /// Whether any step of the way in is there, also an earlier one.
    fn is_known(&self, looks: &[Look]) -> bool {
        looks.iter().any(|look| look.found.iter().any(Option::is_some))
    }

    fn did(&mut self, step: usize) {
        (self.at, self.lost) = (step + 1, None);
    }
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
    /// `goes` is whether the hub does the steps that are known. It only listens otherwise.
    pub fn begin(
        connection: Connection,
        shown: Arc<Shown>,
        tab: Weak<Mutex<Tab>>,
        known: Option<WayIn>,
        goes: bool,
    ) -> Self {
        let log = Arc::<Mutex<Log>>::default();
        let known = known.filter(|way| !way.steps.is_empty());
        let (its, way) = (log.clone(), known.clone().filter(|_| goes));
        let task = tokio::spawn(async move {
            let mut walk = Walk { events: connection.events(), connection, shown, tab, log: its, places: vec![] };
            if let Err(error) = walk.all(way).await {
                tracing::info!("Nobody helps with this sign-in any more: {error}");
                walk.say(Progress::ByHand);
            }
        });
        Self { log, task, known }
    }

    /// What there is to know from now on, if somebody has signed in by now.
    pub async fn end(self, sites: &[String]) -> Option<WayIn> {
        // What was done last may still be on its way.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let steps = std::mem::take(&mut *self.log.lock().await).0;
        let way = WayIn { steps: steps.into_iter().map(|(_, turn)| turn).collect() }.only_in(sites);
        if way.steps.is_empty() { self.known.clone() } else { Some(way.learned(self.known.as_ref(), sites)) }
    }
}

/// Whether a page is one on which somebody begins to sign in: it has a step of theirs, or asks for a password.
pub(crate) async fn is_on(connection: &Connection, session: &str, way: Option<&WayIn>) -> Result<bool> {
    let steps = serde_json::to_string(way.map_or(&[][..], |way| &way.steps)).unwrap_or_default();
    let look = crate::tab::ask(connection, session, &format!("{NOTES}\n__hub.way.look({steps})")).await?;
    let look: Look = serde_json::from_value(look).map_err(|error| BrowserError::Protocol(error.to_string()))?;
    Ok(look.wants_password || look.found.iter().any(Option::is_some))
}

struct Walk {
    connection: Connection,
    events: broadcast::Receiver<crate::cdp::Event>,
    shown: Arc<Shown>,
    tab: Weak<Mutex<Tab>>,
    log: Arc<Mutex<Log>>,
    places: Vec<Place>,
}

impl Walk {
    async fn all(&mut self, way: Option<WayIn>) -> Result<()> {
        let sites = self.tab()?.lock().await.sites().to_vec();
        let mut course = way.map(|way| Course::new(way, sites));
        self.say(if course.is_some() { Progress::Goes } else { Progress::ByHand });
        let mut ticks = tokio::time::interval(LOOK);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                event = self.events.recv() => match event {
                    Ok(event) if event.method == crate::cdp::GONE => return Err(BrowserError::Gone),
                    Ok(event) if event.method == "Runtime.bindingCalled" => self.hear(&event).await,
                    Err(broadcast::error::RecvError::Closed) => return Err(BrowserError::Gone),
                    _ => {}
                },
                _ = ticks.tick() => match self.look(course.as_mut()).await {
                    // One page takes the place of another right now.
                    Ok(()) | Err(BrowserError::Protocol(_) | BrowserError::Page(_)) => {}
                    Err(error) => return Err(error),
                },
            }
        }
    }

    fn tab(&self) -> Result<Arc<Mutex<Tab>>> {
        self.tab.upgrade().ok_or(BrowserError::Gone)
    }

    async fn hear(&self, event: &crate::cdp::Event) {
        let is_ours = self.places.iter().any(|place| Some(&place.session) == event.session.as_ref());
        if !is_ours || event.params["name"] != TELL {
            return;
        }
        match serde_json::from_str(event.params["payload"].as_str().unwrap_or_default()) {
            Ok(told) => self.log.lock().await.add(told),
            Err(error) => tracing::warn!("A step of a sign-in can't be read: {error}"),
        }
    }

    fn say(&self, progress: Progress) {
        let is_new = self.shown.sign_in.send_if_modified(|now| {
            let is_new = *now != progress;
            *now = progress;
            is_new
        });
        if is_new {
            let _ = self.shown.sights.send(Sight::SignIn(progress));
        }
    }

    async fn look(&mut self, course: Option<&mut Course>) -> Result<()> {
        let targets = self.tab()?.lock().await.in_front().await?;
        self.listen_to(targets).await;
        let Some(course) = course else { return Ok(()) };
        let steps = serde_json::to_string(&course.way).unwrap_or_default();
        let mut looks = Vec::new();
        for place in &self.places {
            let look = self.ask(place, &format!("__hub.way.look({steps})")).await;
            match look.and_then(|look| {
                serde_json::from_value::<Look>(look).map_err(|error| BrowserError::Protocol(error.to_string()))
            }) {
                Ok(look) => looks.push(look),
                // Without the page itself there is nothing to go by.
                Err(error) if looks.is_empty() => return Err(error),
                Err(_) => looks.push(Look {
                    address: String::new(),
                    found: vec![],
                    asks: false,
                    wants_password: false,
                    rests: 0.,
                }),
            }
        }
        match course.next(&looks, self.shown.is_used(HANDS_OFF)) {
            Next::Nothing(progress) => self.say(progress),
            Next::Unclear => {}
            Next::Do { step, on } => {
                self.say(Progress::Goes);
                let found = looks[on].found[step];
                let place = self.places[on].clone();
                if let Some(found) = found
                    && !found.is_done
                {
                    self.act(&course.way[step], &place, found.number).await?;
                }
                course.did(step);
            }
        }
        Ok(())
    }

    /// Hears what is done on the page in front and in its frames from now on.
    async fn listen_to(&mut self, targets: Vec<String>) {
        self.places.retain(|place| targets.contains(&place.target));
        for target in &targets {
            if !self.places.iter().any(|place| place.target == *target)
                && let Ok(session) = self.attach(target).await
            {
                self.places.push(Place { target: target.clone(), session });
            }
        }
        // The page itself comes first.
        self.places.sort_by_key(|place| targets.iter().position(|target| *target == place.target));
    }

    async fn attach(&self, target: &str) -> Result<String> {
        let attach = json!({ "targetId": target, "flatten": true });
        let attached = self.connection.call(None, "Target.attachToTarget", attach).await?;
        let session = attached["sessionId"].as_str().unwrap_or_default().to_owned();
        let on = Some(session.as_str());
        self.connection.call(on, "Page.enable", json!({})).await?;
        // Pages can only tell something while this is on.
        self.connection.call(on, "Runtime.enable", json!({})).await?;
        let tell = json!({ "name": TELL, "executionContextName": "hub" });
        self.connection.call(on, "Runtime.addBinding", tell).await?;
        let notes = json!({
            "source": format!("{SCRIPT}\n{NOTES}\n__hub.way.record({TELL});"), "worldName": "hub", "runImmediately": true,
        });
        self.connection.call(on, "Page.addScriptToEvaluateOnNewDocument", notes).await?;
        Ok(session)
    }

    async fn ask(&self, place: &Place, code: &str) -> Result<Value> {
        crate::tab::ask(&self.connection, &place.session, &format!("{NOTES}\n{code}")).await
    }

    async fn act(&self, turn: &Turn, place: &Place, number: u32) -> Result<()> {
        let session = Some(place.session.as_str());
        tokio::time::sleep(PAUSE).await;
        if self.shown.is_used(HANDS_OFF) {
            return Err(BrowserError::Page("They have taken over".into()));
        }
        match &turn.does {
            Does::Press => {
                let spot = self.ask(place, &format!("__hub.target({number})")).await?;
                crate::tab::click(&self.connection, &place.session, (&spot["x"], &spot["y"])).await?;
                // It can have opened a page of its own.
                tokio::time::sleep(PAUSE).await;
                self.tab()?.lock().await.follow().await?;
            }
            Does::Enter => {
                self.ask(place, &format!("__hub.way.focus({number})")).await?;
                let key = Key::read("Enter").ok_or(BrowserError::Gone)?;
                for press in [Press::Down, Press::Up] {
                    self.connection.call(session, "Input.dispatchKeyEvent", key.event(press)).await?;
                }
            }
            Does::Fill(text) => {
                let is_open = self.ask(place, &format!("__hub.focus({number}, {}, true)", json!(text))).await?;
                if is_open != false {
                    self.connection.call(session, "Input.insertText", json!({ "text": text })).await?;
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

    fn way() -> WayIn {
        let steps = vec![
            turn("www.health.example", "button", "Log in", Does::Press),
            turn("id.example", "field", "Number", Does::Fill("123".into())),
            turn("id.example", "button", "Next", Does::Press),
            turn("id.example", "field", "Password", Does::Theirs),
            turn("id.example", "button", "Next", Does::Press),
            turn("www.health.example", "link", "Letters", Does::Press),
        ];
        WayIn { steps }
    }

    fn sites() -> Vec<String> {
        vec!["health.example".into()]
    }

    #[test]
    fn the_way_ends_where_they_are_in() {
        let way = way().only_in(&sites());
        assert_eq!(way.steps.len(), 5);
        assert_eq!((way.through(&sites()), way.asks()), (vec!["id.example".to_owned()], true));
        // Somebody who stays on one website, and has nothing to enter.
        let short = WayIn { steps: vec![turn("www.health.example", "button", "Log in", Does::Press)] };
        assert_eq!(short.clone().only_in(&sites()), short);
    }

    #[test]
    fn what_is_new_each_time_is_a_code() {
        let before = way().only_in(&sites());
        let mut now = before.clone();
        now.steps[1].does = Does::Fill("456".into());
        assert_eq!(now.clone().learned(Some(&before), &sites()).steps[1].does, Does::Theirs);
        // Once it is, it stays one.
        let theirs = now.clone().learned(Some(&before), &sites());
        assert_eq!(now.learned(Some(&theirs), &sites()).steps[1].does, Does::Theirs);
        // A shorter way does not make a longer one forgotten.
        let short = WayIn { steps: vec![before.steps[0].clone()] };
        assert_eq!(short.learned(Some(&before), &sites()), before);
    }

    #[test]
    fn a_detour_is_forgotten() {
        let mut log = Log::default();
        let things = || Some(vec![("button".to_owned(), "By letter".to_owned()), ("button".into(), "By phone".into())]);
        let press = |name: &str| turn("id.example", "button", name, Does::Press);
        log.add(Told { step: press("By letter"), address: "id.example/ways".into(), things: things() });
        log.add(Told { step: press("Order"), address: "id.example/letter".into(), things: Some(vec![]) });
        log.add(Told { step: press("By phone"), address: "id.example/ways".into(), things: things() });
        let number = |text: &str| turn("id.example", "field", "Number", Does::Fill(text.into()));
        for text in ["12", "123"] {
            log.add(Told { step: number(text), address: "id.example/phone".into(), things: None });
        }
        let steps: Vec<Turn> = log.0.into_iter().map(|(_, turn)| turn).collect();
        assert_eq!(steps, [press("By phone"), number("123")]);
    }

    /// A page that has been at rest for long, with these steps on it.
    fn look(address: &str, there: &[usize], asks: bool) -> Look {
        let found = |step| there.contains(&step).then_some(Found { number: 1, is_off: false, is_done: false });
        Look { address: address.into(), found: (0..5).map(found).collect(), asks, wants_password: asks, rests: 5000. }
    }

    #[test]
    fn it_stops_where_only_they_can_go_on() {
        let mut course = Course::new(way().only_in(&sites()), sites());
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
        let mut course = Course::new(way().only_in(&sites()), sites());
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
