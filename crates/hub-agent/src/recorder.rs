//! Writes down what a call does while it runs, and tells the apps, so that nobody has to guess what is going on.
//!
//! Whatever happens inside of a call finds its [`Recorder`] by itself, see [`current`]. Requests to models are recorded
//! for every tool in [`Shared::reply`](crate::Shared::reply), and tools add what only they know.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use hub_ai::{Lookup, LookupKind, Piece, Reply};
use hub_protocol::{
    activity::ModelRequest,
    ai::{
        AiChoice, AiEvent, Call, Made,
        record::{Act, Did, Kept, Record, WebPage},
    },
};
use hub_words::shortened;
use jiff::Timestamp;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    account::{Account, lock},
    hidden, journal,
};

/// How often apps hear of what is new. Models write faster than people can read.
const PACE: Duration = Duration::from_millis(120);

tokio::task_local! {
    static CURRENT: Arc<Recorder>;
}

/// The recorder of the call that this runs in, if it is in one.
pub fn current() -> Option<Arc<Recorder>> {
    CURRENT.try_with(Arc::clone).ok()
}

/// Says what the call that this runs in works on, by the names that people know it by. An id in its input tells them
/// nothing.
pub fn about<'a>(names: impl IntoIterator<Item = &'a str>) {
    const MOST: usize = 3;
    let names: Vec<_> = names.into_iter().filter(|name| !name.trim().is_empty()).collect();
    let Some(recorder) = current().filter(|_| !names.is_empty()) else { return };
    let shown = names.iter().take(MOST).map(|name| shortened(name, 80)).collect::<Vec<_>>().join(", ");
    let more = names.len().saturating_sub(MOST);
    let about = if more > 0 { format!("{shown} and {more} more") } else { shown };
    lock(&recorder.record).about = Some(about);
    *lock(&recorder.has_news) = true;
}

/// Says what the call that this runs in turns out to do, when its input alone does not tell, such as “Reading an email”.
pub fn doing(what: &str) {
    let Some(recorder) = current() else { return };
    lock(&recorder.record).title = Some(what.to_owned());
    *lock(&recorder.has_news) = true;
}

/// What the calls that run right now have done so far, by the id of the call in the books.
#[derive(Default)]
pub struct Running(Mutex<HashMap<Uuid, Weak<Recorder>>>);

impl Running {
    /// As people may see it.
    pub fn record(&self, call: Uuid) -> Record {
        let recorder = lock(&self.0).get(&call).and_then(Weak::upgrade);
        recorder.map(|recorder| hidden::record(&recorder.so_far())).unwrap_or_default()
    }
}

pub struct Recorder {
    account: Arc<Account>,
    /// As the apps know it.
    call: Call,
    began: Instant,
    record: Mutex<Record>,
    /// Whether the apps don't know everything yet.
    has_news: Mutex<bool>,
}

/// One act in a [`Recorder`].
#[derive(Clone, Copy)]
pub struct Place(usize);

impl Recorder {
    pub fn new(account: Arc<Account>, call: Call) -> Arc<Self> {
        let recorder = Arc::new(Self {
            began: Instant::now(),
            record: Mutex::default(),
            has_news: Mutex::default(),
            call,
            account,
        });
        let mut running = lock(&recorder.account.running.0);
        running.retain(|_, recorder| recorder.strong_count() > 0);
        running.insert(recorder.call.id, Arc::downgrade(&recorder));
        drop(running);
        recorder
    }

    /// Runs the call and tells the apps what is new as long as it does. Returns everything that it did.
    pub async fn during<T>(self: &Arc<Self>, work: impl Future<Output = T>) -> T {
        let work = CURRENT.scope(self.clone(), work);
        tokio::pin!(work);
        let mut pace = tokio::time::interval(PACE);
        pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                done = &mut work => return done,
                _ = pace.tick() => self.tell(),
            }
        }
    }

    fn tell(&self) {
        if std::mem::take(&mut *lock(&self.has_news)) {
            let record = hidden::record(&self.so_far());
            self.account.emit(AiEvent::Call { call: Call { record, ..self.call.clone() } });
        }
    }

    fn so_far(&self) -> Record {
        lock(&self.record).clone()
    }

    /// What there is to keep of it. Whatever still went on has ended with the call.
    pub fn finish(&self) -> Record {
        let now = self.now();
        let mut record = self.so_far();
        for act in &mut record.acts {
            act.took.get_or_insert(now.saturating_sub(act.at));
        }
        record.milliseconds = Some(now);
        record
    }

    fn now(&self) -> u64 {
        self.began.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
    }

    /// Something begins.
    pub fn begin(&self, did: Did) -> Place {
        let mut record = lock(&self.record);
        record.acts.push(Act { did, at: self.now(), took: None, problem: None });
        *lock(&self.has_news) = true;
        Place(record.acts.len() - 1)
    }

    /// More is known about it.
    pub fn change(&self, place: Place, change: impl FnOnce(&mut Did)) {
        if let Some(act) = lock(&self.record).acts.get_mut(place.0) {
            change(&mut act.did);
            *lock(&self.has_news) = true;
        }
    }

    /// It is over, with a problem if it didn't work.
    pub fn end(&self, place: Place, problem: Option<String>) {
        let now = self.now();
        if let Some(act) = lock(&self.record).acts.get_mut(place.0) {
            act.took.get_or_insert(now.saturating_sub(act.at));
            act.problem = problem.or(act.problem.take());
            *lock(&self.has_news) = true;
        }
    }

    /// Puts something aside that is too large for the conversation, for whoever wants to see it. The work goes on without
    /// it if that fails.
    pub async fn keep(&self, media_type: &str, content: &[u8]) -> Option<Kept> {
        let kept = self.account.books.keep(self.call.conversation, media_type, content).await;
        kept.inspect_err(|error| tracing::warn!("Something that a step did could not be kept: {error}")).ok()
    }

    async fn keep_json(&self, content: &impl Serialize) -> Option<Kept> {
        self.keep("application/json", &serde_json::to_vec(content).ok()?).await
    }

    /// Adds the words that an answer is based on to the pages that they are from.
    pub fn cite(&self, cites: Vec<hub_ai::Cite>) {
        let mut record = lock(&self.record);
        for cite in cites {
            let mut pages = record.acts.iter_mut().rev().filter_map(|act| match &mut act.did {
                Did::Searched { pages, .. } => pages.iter_mut().find(|page| page.address == cite.page.address),
                Did::Opened { page, .. } => Some(page).filter(|page| page.address == cite.page.address),
                _ => None,
            });
            if let Some(page) = pages.next() {
                if page.title.is_empty() {
                    page.title = cite.page.title;
                }
                if !cite.quote.is_empty() && !page.quotes.contains(&cite.quote) {
                    page.quotes.push(cite.quote);
                }
            }
        }
        *lock(&self.has_news) = true;
    }
}

/// Follows a request to a model that a call makes itself.
pub struct Request {
    recorder: Arc<Recorder>,
    by: AiChoice,
    asked: Place,
    thought: Option<Place>,
    /// What the provider does on the web, by its own id for it.
    lookups: Vec<(Lookup, Place)>,
}

impl Request {
    /// None outside of calls, because the answers of the assistant itself are shown anyway.
    pub fn begin(by: &AiChoice) -> Option<Self> {
        let recorder = current()?;
        let asked = recorder.begin(Did::Asked { by: by.clone(), made: None, request: None });
        Some(Self { recorder, by: by.clone(), asked, thought: None, lookups: Vec::new() })
    }

    pub fn hear(&mut self, piece: &Piece) {
        match piece {
            Piece::Thinking(bit) => {
                let recorder = &self.recorder;
                let thought = *self.thought.get_or_insert_with(|| recorder.begin(Did::Thought { text: String::new() }));
                recorder.change(thought, |did| {
                    if let Did::Thought { text } = did {
                        text.push_str(if text.is_empty() { bit.trim_start() } else { bit });
                    }
                });
            }
            Piece::Web(lookup) => {
                self.has_thought();
                self.look_up(lookup);
            }
            Piece::Text(_) | Piece::Call(_) | Piece::Input(_) => self.has_thought(),
        }
    }

    fn has_thought(&mut self) {
        if let Some(thought) = self.thought.take() {
            self.recorder.end(thought, None);
        }
    }

    fn look_up(&mut self, newer: &Lookup) {
        let known = self.lookups.iter().position(|(lookup, _)| lookup.id == newer.id);
        let (lookup, place) = match known {
            Some(at) => {
                let (lookup, place) = &mut self.lookups[at];
                lookup.update(newer.clone());
                let did = did(lookup, &self.by);
                self.recorder.change(*place, |old| *old = did);
                (&*lookup, *place)
            }
            None => {
                let place = self.recorder.begin(did(newer, &self.by));
                self.lookups.push((newer.clone(), place));
                (newer, place)
            }
        };
        if lookup.done {
            self.recorder.end(place, lookup.problem.clone());
        }
    }

    pub async fn end(mut self, asked: &hub_ai::Request<'_>, answer: Result<(&Reply, Made), String>) {
        self.has_thought();
        match answer {
            Ok((reply, made)) => {
                let (input, output) = (journal::input(asked), journal::output(reply));
                let whole = ModelRequest { at: Timestamp::now(), made: made.clone(), input, output };
                let request = self.recorder.keep_json(&whole).await;
                let by = made.by.clone();
                self.recorder.change(self.asked, |did| *did = Did::Asked { by, made: Some(made), request });
                self.recorder.cite(reply.cites());
                self.recorder.end(self.asked, None);
            }
            Err(problem) => self.recorder.end(self.asked, Some(problem)),
        }
        // Nothing goes on after the answer, whether the provider says so or not.
        for (_, place) in &self.lookups {
            self.recorder.end(*place, None);
        }
    }
}

fn did(lookup: &Lookup, by: &AiChoice) -> Did {
    let page = |page: &hub_ai::Page| WebPage {
        address: page.address.clone(),
        title: page.title.clone(),
        age: page.age.clone(),
        quotes: Vec::new(),
    };
    let at = |address: &String| WebPage { address: address.clone(), ..WebPage::default() };
    match &lookup.what {
        LookupKind::Search(queries) => Did::Searched {
            with: by.provider.clone(),
            queries: queries.clone(),
            pages: lookup.pages.iter().map(page).collect(),
        },
        LookupKind::Open(address) => {
            Did::Opened { page: lookup.pages.first().map_or_else(|| at(address), page), picture: None }
        }
        LookupKind::Find { address, text } => Did::LookedFor { text: text.clone(), page: at(address) },
        LookupKind::Program(program) => Did::Ran { program: program.clone() },
    }
}
