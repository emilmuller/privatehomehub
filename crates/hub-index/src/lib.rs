//! Everything in the hub that can be found, whichever part of it keeps it.
//!
//! - **Who may see it** decides where it stands. Each [`Audience`] has a [`Shelf`] in a folder of its own, and a
//!   [`Reader`] names the shelves that somebody can open. What stands on another one is not left out of an answer, it was
//!   never looked at, so not even the order of the hits says anything about it.
//! - **A second look** at whoever keeps a thing comes before it is shown. If it is gone or belongs to others by now, it is
//!   left out, even if the index has not heard of it.
//! - **Everything is found by itself.** What is in the databases of the family and of each person needs nothing, also in
//!   tables that the AI makes (see [`HomeSource`]). Whoever keeps books of their own is a [`Source`].
//! - **At once**: what has changed is taken in before the next answer.
//!
//! The index can be made again at any time, so it is in no backup and no restore point. What people search for is not
//! written down anywhere.

mod ahead;
mod home;
mod news;
mod read;
mod reader;
mod routes;
mod source;
mod work;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock},
    time::Duration,
};

use hub_home::{Home, PrivateHomes};
use hub_protocol::search::{Find, Finds, Found};
use hub_search::{Hit, Model, Question, Shelf, search};
use tokio::sync::{Notify, broadcast, oneshot};
use uuid::Uuid;

pub use ahead::{Ahead, ahead};
pub use home::HomeSource;
pub use hub_search::{Key, Part, Thing};
pub use news::{Change, How, News};
pub use reader::Reader;
pub use routes::router;
pub use source::{Audience, HIDDEN, OPEN, OUTSIDE, Source, is_private, version_from, version_of};

use source::PRIVATE;
use work::Pending;

/// How long an answer waits for what has just changed. If it takes longer, it is found the next time.
const PATIENCE: Duration = Duration::from_millis(400);

/// Nobody reads more in one go.
const MOST: u32 = 100;

/// Everything that can be found. Cheap to clone.
#[derive(Clone)]
pub struct Index(Arc<Inner>);

struct Inner {
    folder: PathBuf,
    sources: RwLock<Vec<Arc<dyn Source>>>,
    models: RwLock<Vec<Arc<dyn Model>>>,
    places: Mutex<HashMap<Audience, Arc<Place>>>,
    pending: Mutex<HashMap<Audience, Pending>>,
    /// Something has changed.
    news: Notify,
    /// Who waits until the news from before has come in.
    marks: Mutex<HashMap<Uuid, oneshot::Sender<()>>>,
    /// The model has something to read.
    unread: Notify,
    /// What has just changed, for whoever wants to know at once.
    heard: broadcast::Sender<News>,
}

/// A shelf, and whose turn it is to put something on it.
struct Place {
    shelf: Shelf,
    turn: tokio::sync::Mutex<()>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Index {
    pub fn new(folder: PathBuf) -> Self {
        Self(Arc::new(Inner {
            folder,
            sources: RwLock::default(),
            models: RwLock::default(),
            places: Mutex::default(),
            pending: Mutex::default(),
            news: Notify::new(),
            marks: Mutex::default(),
            unread: Notify::new(),
            heard: broadcast::channel(news::MOST_WAITING).0,
        }))
    }

    /// Adds a part of the hub that has something to find. Call it before [`work`](Self::work).
    pub fn add(&self, source: Arc<dyn Source>) {
        self.0.sources.write().unwrap_or_else(PoisonError::into_inner).push(source);
    }

    /// Adds what is in the database of the family and in the private one of each person. Call it after the others, because
    /// it leaves out what they tell about.
    pub fn add_homes(&self, home: Home, private_homes: PrivateHomes) {
        let told = self.sources().iter().flat_map(|source| source.kinds()).copied().collect();
        self.add(Arc::new(HomeSource::new(home, private_homes, told)));
    }

    /// The model that reads meanings from now on. Until it has read everything, the one before it goes on answering, so keep
    /// that one in the list for as long: the newest comes last.
    pub fn read_with(&self, models: Vec<Arc<dyn Model>>) {
        *self.0.models.write().unwrap_or_else(PoisonError::into_inner) = models;
        self.0.unread.notify_one();
    }

    /// Says that these are new, different or gone, for these people. If something moves from one audience to another, call
    /// it for both. It only takes a note, and thousands of ids are no problem.
    pub fn changed(&self, source: &'static str, audience: Audience, ids: impl IntoIterator<Item = Uuid>) {
        self.note(audience, |pending| pending.soon.extend(ids.into_iter().map(|id| (source, id))));
    }

    /// Takes these in without telling anybody, because they are only new here, such as the old mail of a mailbox that
    /// somebody adds.
    pub fn brought(&self, source: &'static str, audience: Audience, ids: impl IntoIterator<Item = Uuid>) {
        self.note(audience, |pending| pending.later.extend(ids.into_iter().map(|id| (source, id))));
    }

    /// Says that anything can be different, because the source has gone back to an earlier time, for instance. Everything is
    /// compared, and only what is different is read again.
    pub fn look_again(&self, source: &'static str, audience: Audience) {
        self.note(audience, |pending| _ = pending.compare.insert(source));
    }

    /// Hears of everything that somebody changes from now on, wherever in the hub it is kept. What is only taken in because
    /// the hub was started, or because the index is made again, is no news.
    pub fn news(&self) -> broadcast::Receiver<News> {
        self.0.heard.subscribe()
    }

    /// Says that a mark is back, for a source that hears of changes in its own way. See [`Source::send_mark`].
    pub fn arrived(&self, mark: Uuid) {
        if let Some(waits) = lock(&self.0.marks).remove(&mark) {
            // Whoever has given up does not hear it.
            let _ = waits.send(());
        }
    }

    fn note(&self, audience: Audience, note: impl FnOnce(&mut Pending)) {
        note(lock(&self.0.pending).entry(audience).or_default());
        self.0.news.notify_one();
    }

    /// Takes a shelf away with everything on it, because the account is gone or a chat has ended.
    pub async fn forget(&self, audience: Audience) -> anyhow::Result<()> {
        lock(&self.0.pending).remove(&audience);
        let place = lock(&self.0.places).remove(&audience);
        if let Some(place) = &place {
            // Whoever is writing finishes first.
            let _turn = place.turn.lock().await;
        }
        drop(place);
        let folder = self.folder_of(audience);
        if tokio::fs::try_exists(&folder).await? {
            tokio::fs::remove_dir_all(folder).await?;
        }
        Ok(())
    }

    fn folder_of(&self, audience: Audience) -> PathBuf {
        self.0.folder.join(match audience {
            Audience::Home => "home".to_owned(),
            Audience::Own(id) => id.simple().to_string(),
        })
    }

    fn sources(&self) -> Vec<Arc<dyn Source>> {
        self.0.sources.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn source(&self, name: &str) -> Option<Arc<dyn Source>> {
        self.0.sources.read().unwrap_or_else(PoisonError::into_inner).iter().find(|s| s.name() == name).cloned()
    }

    fn models(&self) -> Vec<Arc<dyn Model>> {
        self.0.models.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    async fn place(&self, audience: Audience) -> anyhow::Result<Arc<Place>> {
        if let Some(place) = lock(&self.0.places).get(&audience) {
            return Ok(place.clone());
        }
        let this = self.clone();
        // Two must not open the same folder, so the list stays locked meanwhile. It takes a few milliseconds.
        tokio::task::spawn_blocking(move || {
            let mut places = lock(&this.0.places);
            if let Some(place) = places.get(&audience) {
                return Ok(place.clone());
            }
            let folder = this.folder_of(audience);
            let is_new = !folder.exists();
            let place = Arc::new(Place { shelf: Shelf::open(&folder)?, turn: Default::default() });
            places.insert(audience, place.clone());
            if is_new {
                this.look_at_everything_again(audience);
            }
            Ok(place)
        })
        .await?
    }

    /// Looks for something on the shelves of this reader, and on no others.
    pub async fn search(&self, reader: &Reader, find: &Find) -> anyhow::Result<Finds> {
        let audiences = reader.audiences();
        self.catch_up_quickly(audiences).await;
        let mut places = Vec::new();
        for audience in audiences {
            places.push(self.place(*audience).await?);
        }
        let suggested = if find.is_typing {
            self.sources().iter().for_each(|source| source.get_ready());
            Vec::new()
        } else {
            self.look_for(audiences, &find.text).await
        };

        let most = find.most.clamp(1, MOST) as usize;
        let mut finds = Finds::default();
        let mut skip = find.skip as usize;
        // Usually once. More often only if things have just disappeared.
        for _ in 0..3 {
            let (hits, total) = {
                let (find, places, models) = (find.clone(), places.clone(), self.models());
                let (suggested, most) = (suggested.clone(), most - finds.finds.len());
                let except = reader.except.clone();
                let without = [(reader.only_open, PRIVATE), (!reader.with_hidden, HIDDEN)];
                let without: Vec<&str> =
                    without.into_iter().filter_map(|(leaves, what)| leaves.then_some(what)).collect();
                tokio::task::spawn_blocking(move || {
                    let shelves: Vec<&Shelf> = places.iter().map(|place| &place.shelf).collect();
                    let kinds: Vec<&str> = find.kinds.iter().map(String::as_str).collect();
                    let models: Vec<&dyn Model> = models.iter().map(|model| &**model).collect();
                    let question = Question {
                        text: &find.text,
                        kinds: &kinds,
                        from: find.from,
                        until: find.until,
                        without: &without,
                        except: &except,
                        skip,
                        most,
                        suggested: &suggested,
                        is_typing: find.is_typing,
                    };
                    search(&shelves, &question, &models).map(|hits| (hits.hits, hits.total))
                })
                .await??
            };
            skip += hits.len();
            let wanted = hits.len();
            let there = self.still_there(reader, hits).await;
            let gone = wanted - there.len();
            finds.total = total.saturating_sub(gone) as u32;
            finds.finds.extend(there.into_iter().map(found));
            if gone == 0 || finds.finds.len() >= most || skip >= total {
                break;
            }
        }
        Ok(finds)
    }

    /// Asks those who can look at more than words.
    async fn look_for(&self, audiences: &[Audience], text: &str) -> Vec<(usize, Key, f32)> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let sources = self.sources();
        let asked = sources.iter().flat_map(|source| {
            audiences.iter().enumerate().map(move |(shelf, audience)| async move {
                match source.look_for(*audience, text).await {
                    Ok(found) => found.into_iter().map(|(id, fit)| (shelf, Key::new(source.name(), id), fit)).collect(),
                    Err(error) => {
                        tracing::error!("Looking for something in {} failed: {error:#}", source.name());
                        Vec::new()
                    }
                }
            })
        });
        futures::future::join_all(asked).await.concat()
    }

    /// Leaves out what is not there any more, or not for this reader. If nobody can say, it is not shown.
    async fn still_there(&self, reader: &Reader, hits: Vec<Hit>) -> Vec<Hit> {
        let audiences = reader.audiences();
        let mut asked: HashMap<(usize, String), Vec<Uuid>> = HashMap::new();
        for hit in &hits {
            asked.entry((hit.shelf, hit.key.source.to_string())).or_default().push(hit.key.id);
        }
        let asked = asked.into_iter().map(|((shelf, name), ids)| async move {
            let source = self.source(&name)?;
            match source.still_there(audiences[shelf], &ids).await {
                Ok(there) => {
                    let gone: Vec<Uuid> = ids.into_iter().filter(|id| !there.contains(id)).collect();
                    if !gone.is_empty() {
                        self.changed(source.name(), audiences[shelf], gone);
                    }
                    Some(((shelf, name), read::shown(reader, &*source, audiences[shelf], there).await))
                }
                Err(error) => {
                    tracing::error!("Nobody knows whether something from {name} is still there: {error:#}");
                    None
                }
            }
        });
        let there: HashMap<_, _> = futures::future::join_all(asked).await.into_iter().flatten().collect();
        let is_there = |hit: &Hit| {
            there.get(&(hit.shelf, hit.key.source.to_string())).is_some_and(|there| there.contains(&hit.key.id))
        };
        hits.into_iter().filter(is_there).collect()
    }
}

fn found(hit: Hit) -> Found {
    Found {
        source: hit.key.source.into_owned(),
        id: hit.key.id,
        kind: hit.kind,
        title: hit.title,
        within: hit.within,
        at: hit.at,
        page: hit.part.page,
        part: hit.part.name,
        part_id: hit.part.id,
        text: hit.part.text,
        marks: hit.marks.into_iter().map(|mark| (mark.start as u32, mark.end as u32)).collect(),
        private: hit.labels.iter().any(|label| label == PRIVATE),
        score: hit.score,
    }
}
