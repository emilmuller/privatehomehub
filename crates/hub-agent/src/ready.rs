//! Before a model can answer, it has to read the instructions, the tools and what was said so far. At home that often takes
//! longer than the answer itself, and many programs load the model only when somebody asks. So the hub lets it read all of
//! that as soon as someone begins to write. The program keeps what the model has read for the next request that begins the
//! same way.
//!
//! Only at home, because everywhere else reading costs money. Nobody has to wait for it: when the model is needed for
//! something else, it stops.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use hub_ai::{Model, Request};
use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use crate::{
    account::Account,
    books::{Body, Entry, Talk},
    context::{self, Scene, Seen},
    standins::{Candidate, Payer},
};

#[derive(Default)]
pub struct Ready {
    /// So many requests wait for a model at home.
    requests: AtomicUsize,
    reading: Mutex<Option<Reading>>,
}

struct Reading {
    beginning: u64,
    /// It stops when this is gone.
    _goes_on: oneshot::Sender<()>,
    /// Closed as soon as it is through.
    end: watch::Receiver<()>,
}

/// A request to a model at home, as long as this is there.
pub struct Needed<'a>(&'a Ready);

impl Drop for Needed<'_> {
    fn drop(&mut self) {
        self.0.requests.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Ready {
    /// Comes before every request to a model at home. If the model is just reading what this one begins with, it is through
    /// sooner than if it began again.
    pub async fn needs(&self, who: &Candidate, request: &Request<'_>) -> Needed<'_> {
        self.needs_from(beginning(who, request)).await
    }

    async fn needs_from(&self, beginning: u64) -> Needed<'_> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        let needed = Needed(self);
        let reading = self.reading.lock().take();
        if let Some(mut reading) = reading.filter(|reading| reading.beginning == beginning) {
            // Nothing is ever sent there, so this is the end.
            let _ = reading.end.changed().await;
        }
        needed
    }

    /// Reads something, unless the models at home have better things to do or read just that already.
    async fn read(&self, beginning: u64, reads: impl Future<Output = ()>) {
        let (goes_on, stops) = oneshot::channel();
        let (_ends, end) = watch::channel(());
        {
            let mut reading = self.reading.lock();
            let is_read = |now: &Reading| now.beginning == beginning && now.end.has_changed().is_ok();
            if self.requests.load(Ordering::SeqCst) > 0 || reading.as_ref().is_some_and(is_read) {
                return;
            }
            *reading = Some(Reading { beginning, _goes_on: goes_on, end });
        }
        tokio::select! {
            _ = stops => {}
            () = reads => {}
        }
    }
}

/// What the program of a model can keep for the next request.
fn beginning(who: &Candidate, request: &Request<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&who.choice.name, request.system).hash(&mut hasher);
    request.tools.iter().for_each(|tool| tool.name.hash(&mut hasher));
    hasher.finish()
}

/// Lets the model for this conversation read everything that comes before what someone is writing now.
pub fn begin(account: &Arc<Account>, talk: Talk) {
    let reader = account.clone();
    account.beside(async move {
        if let Err(error) = read(&reader, &talk).await {
            tracing::debug!(%error, "The model at home didn't get ready");
        }
    });
}

async fn read(account: &Arc<Account>, talk: &Talk) -> anyhow::Result<()> {
    /// A large model can take minutes to load.
    const LONGEST: Duration = Duration::from_secs(5 * 60);
    let line = account.line(&talk.shown).await?;
    let Some(who) = line.iter().find(|who| account.hub.absence(who).is_none()) else { return Ok(()) };
    if !who.model.is_at_home() {
        return Ok(());
    }
    let seen = beforehand(account, talk).await?;
    if seen.size() > context::most(&who.model, false) {
        // It writes notes about the conversation first, and goes on with those.
        return Ok(());
    }
    let endpoint = match &who.payer {
        Payer::Person(own) => own.endpoint_of(who, false).await?,
        Payer::Home(_) => who.model.endpoint.clone(),
    };
    let model = Model { endpoint, web_search: false, ..who.model.clone() };
    let conversation = talk.shown.id.to_string();
    let request = Request { max_output: Some(1), ..seen.request("ready", &conversation, false) };
    let reads = async {
        let answer = account.hub.spending.client().reply(&model, &request, |_| {});
        if let Ok(Err(error)) = tokio::time::timeout(LONGEST, answer).await {
            tracing::debug!(%error, model = model.name, "The model at home didn't get ready");
        }
    };
    account.hub.ready.read(beginning(who, &request), reads).await;
    Ok(())
}

/// The conversation as it will be when the next message comes. Nothing of it is written down.
async fn beforehand(account: &Arc<Account>, talk: &Talk) -> anyhow::Result<Seen> {
    let now = Timestamp::now();
    let entry = |body| Entry { id: Uuid::nil(), created_at: now, body };
    let mut path = account.books.path(talk.head).await?;
    let scene = Scene::of(account, talk).await?;
    let setup = context::setup(account, talk, &scene).await?;
    if context::differs(&path, &setup) {
        path.push(entry(setup));
    }
    let in_use = context::in_use(&path);
    let secrecy = talk.secrecy.clone().and(scene.secrecy());
    path.extend(context::news(account, talk, &secrecy, &scene, &path, &in_use).await?.map(entry));
    let note = context::note(now, &account.time_zone().await?, None);
    path.push(entry(Body::Person { content: vec![], note, pressed: None }));
    path.extend(context::pause(&path, now).map(entry));
    Ok(Seen::of(&path))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    #[tokio::test]
    async fn it_only_reads_what_is_of_use() {
        let ready = Ready::default();
        let through = AtomicBool::new(false);
        let slowly = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            through.store(true, Ordering::SeqCst);
        };
        // Whoever needs the same waits for it, and nothing else begins meanwhile.
        tokio::join!(ready.read(1, slowly), async {
            tokio::task::yield_now().await;
            ready.read(1, async { panic!("it reads that already") }).await;
            let needed = ready.needs_from(1).await;
            assert!(through.load(Ordering::SeqCst));
            ready.read(2, async { panic!("the model is needed") }).await;
            drop(needed);
        });
        // For something else it stops at once, also when somebody begins to write in another chat.
        tokio::join!(ready.read(1, std::future::pending()), async {
            tokio::task::yield_now().await;
            ready.needs_from(2).await;
        });
        tokio::join!(ready.read(1, std::future::pending()), ready.read(2, async {}));
        ready.read(2, async { through.store(false, Ordering::SeqCst) }).await;
        assert!(!through.load(Ordering::SeqCst), "it is free again afterwards");
    }
}
