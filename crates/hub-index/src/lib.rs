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
mod rerank;
mod routes;
mod source;
mod touched;
mod work;

use std::{
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock},
    time::Duration,
};

use futures::future::join_all;
use hub_home::{Circles, Home, PrivateHomes};
use hub_protocol::{
    self as protocol,
    search::{Find, Finds, Found},
};
use hub_search::{Hit, Model, Question, SearchError, Shelf, search};
use tokio::sync::{Notify, broadcast, oneshot};
use uuid::Uuid;

pub use ahead::{Ahead, ahead};
pub use home::HomeSource;
pub use hub_search::{Key, Part, Thing};
pub use news::{Change, How, News};
pub use reader::Reader;
pub use rerank::Reranker;
pub use routes::router;
pub use source::{Across, Audience, HIDDEN, OPEN, OUTSIDE, Only, Source, is_private, version_from, version_of};
pub use touched::{Touch, Touched, gone, touched, watched};

use source::PRIVATE;
use work::Pending;

/// How long an answer waits for what has just changed. If it takes longer, it is found the next time.
const PATIENCE: Duration = Duration::from_millis(400);

/// Nobody reads more in one go.
const MOST: u32 = 200;

/// Everything that can be found. Cheap to clone.
#[derive(Clone)]
pub struct Index(Arc<Inner>);

struct Inner {
    folder: PathBuf,
    sources: RwLock<Vec<Arc<dyn Source>>>,
    models: RwLock<Models>,
    reranker: RwLock<Option<Arc<dyn Reranker>>>,
    /// Who is in which circle.
    circles: RwLock<Option<Circles>>,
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

#[derive(Clone, Default)]
struct Models {
    reading: Option<Arc<dyn Model>>,
    before: Option<Arc<dyn Model>>,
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
            reranker: RwLock::default(),
            circles: RwLock::default(),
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
    pub fn add_homes(&self, home: Home, private_homes: PrivateHomes, across: Arc<dyn Across>) {
        self.add_circles(private_homes.circles().clone());
        let told = self.sources().iter().flat_map(|source| source.kinds()).copied().collect();
        self.add(Arc::new(HomeSource::new(home, private_homes, across, told)));
    }

    /// Lets people find what is on the shelves of the circles that they are in.
    pub fn add_circles(&self, circles: Circles) {
        *self.0.circles.write().unwrap_or_else(PoisonError::into_inner) = Some(circles);
    }

    /// The model that reads everything from now on. The one before it goes on answering until that is done, so it is needed
    /// for as long. Without any, only words are found.
    pub fn read_with(&self, model: Option<Arc<dyn Model>>, before: Option<Arc<dyn Model>>) {
        *self.0.models.write().unwrap_or_else(PoisonError::into_inner) = Models { reading: model, before };
        self.0.unread.notify_one();
    }

    /// Lets this put the best of what was found in order. Nobody does it otherwise.
    pub fn rerank_with(&self, reranker: Option<Arc<dyn Reranker>>) {
        *self.0.reranker.write().unwrap_or_else(PoisonError::into_inner) = reranker;
    }

    /// How many pieces of text the newest model has not read yet, and how many there are.
    pub async fn progress(&self) -> anyhow::Result<(u64, u64)> {
        let places: Vec<Arc<Place>> = lock(&self.0.places).values().cloned().collect();
        let Some(model) = self.reading() else { return Ok((0, 0)) };
        tokio::task::spawn_blocking(move || {
            places.iter().try_fold((0, 0), |(left, all), place| {
                let (more, pieces) = place.shelf.progress(model.name())?;
                Ok((left + more, all + pieces))
            })
        })
        .await?
    }

    /// Says that these are new, different or gone, for these people. If something moves from one audience to another, call
    /// it for both. It only takes a note, and thousands of ids are no problem.
    pub fn changed(&self, source: &'static str, audience: Audience, ids: impl IntoIterator<Item = Uuid>) {
        let ids = ids.into_iter().inspect(|id| touched(source, *id, Touch::Changed, Some(audience)));
        self.note(audience, |pending| pending.soon.extend(ids.map(|id| (source, id))));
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

    /// The model that reads what is new.
    fn reading(&self) -> Option<Arc<dyn Model>> {
        self.0.models.read().unwrap_or_else(PoisonError::into_inner).reading.clone()
    }

    /// Those that can answer.
    fn models(&self) -> Vec<Arc<dyn Model>> {
        let Models { reading, before } = self.0.models.read().unwrap_or_else(PoisonError::into_inner).clone();
        reading.into_iter().chain(before).collect()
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

    /// The shelves that this reader can open right now. Whoever has left a circle does not find anything of it from that
    /// moment on.
    fn audiences(&self, reader: &Reader) -> Vec<Audience> {
        let circles = self.0.circles.read().unwrap_or_else(PoisonError::into_inner);
        let theirs = reader.person.zip(circles.as_ref()).map(|(person, circles)| circles.of(person));
        let of_the_chat = reader.circle.zip(circles.as_ref()).and_then(|(circle, circles)| circles.get(circle));
        let theirs = theirs.into_iter().flatten().chain(of_the_chat).map(|circle| Audience::Own(circle.id));
        reader.audiences().iter().copied().chain(theirs).collect()
    }

    /// Whether something from this part of the hub can prove what a page of the wiki says, see [`Source::is_evidence`].
    pub fn is_evidence(&self, source: &str) -> bool {
        self.source(source).is_none_or(|source| source.is_evidence())
    }

    /// Looks for something on the shelves of this reader, and on no others.
    pub async fn search(&self, reader: &Reader, find: &Find) -> anyhow::Result<Finds> {
        let mut audiences = self.audiences(reader);
        // A page can only rest on what everybody can see who reads it.
        let for_others = find.source_for.map(|page| {
            audiences.retain(|audience| *audience == Audience::Home || may_see(page, *audience));
            reader.clone().without_hidden()
        });
        let (reader, audiences) = (for_others.as_ref().unwrap_or(reader), &*audiences);
        self.catch_up_quickly(audiences).await;
        let mut places = Vec::new();
        for audience in audiences {
            places.push(self.place(*audience).await?);
        }
        let with = self.with(audiences, &find.with).await;
        let reach = if reader.only_open { vec![Audience::Home] } else { audiences.to_vec() };
        let only = Only { kinds: find.kinds.clone(), with, from: find.from, until: find.until, reach };
        let suggested = if find.is_typing {
            self.sources().iter().for_each(|source| source.get_ready());
            self.models().iter().for_each(|model| model.get_ready());
            Vec::new()
        } else {
            self.look_for(audiences, &find.text, &only).await
        };

        let (skip, most) = (find.skip as usize, find.most.clamp(1, MOST) as usize);
        let reranker = self.0.reranker.read().unwrap_or_else(PoisonError::into_inner).clone();
        let is_for_the_best = !find.is_typing && !find.is_newest_first && !find.text.trim().is_empty();
        let reranker = reranker.filter(|_| skip < rerank::BEST && is_for_the_best);
        let (hits, total) = match reranker {
            None => self.hits((reader, audiences), &places, find, (&only, &suggested), (skip, most)).await?,
            Some(reranker) => {
                // Always the same ones, or something could be on two pages and something else on none.
                let first = (0, rerank::BEST.max(skip + most));
                let (hits, total) = self.hits((reader, audiences), &places, find, (&only, &suggested), first).await?;
                let hits = rerank::reranked(&*reranker, &find.text, hits, &suggested).await;
                (hits.into_iter().skip(skip).take(most).collect(), total)
            }
        };
        Ok(Finds { finds: hits.into_iter().map(|hit| found(hit, reader, audiences)).collect(), total: total as u32 })
    }

    /// What is on these shelves and still there, from the best but so many, and how much there is in all.
    async fn hits(
        &self,
        (reader, audiences): (&Reader, &[Audience]),
        places: &[Arc<Place>],
        find: &Find,
        (only, suggested): (&Only, &[(usize, Key, f32)]),
        (mut skip, most): (usize, usize),
    ) -> anyhow::Result<(Vec<Hit>, usize)> {
        let mut all = Vec::new();
        // Usually once. More often only if things have just disappeared.
        for n in 1.. {
            let (hits, total) = {
                let (find, places, models) = (find.clone(), places.to_vec(), self.models());
                let (only, suggested, most) = (only.clone(), suggested.to_vec(), most - all.len());
                let except = reader.except.clone();
                let sources = if find.source_for.is_some() { self.sources() } else { Vec::new() };
                let own_words = sources.iter().filter(|source| !source.is_evidence()).map(|source| source.name());
                let own_words: Vec<&str> = own_words.collect();
                let without = [(reader.only_open, PRIVATE), (!reader.with_hidden, HIDDEN)];
                let without: Vec<&str> =
                    without.into_iter().filter_map(|(leaves, what)| leaves.then_some(what)).collect();
                tokio::task::spawn_blocking(move || {
                    let shelves: Vec<&Shelf> = places.iter().map(|place| &place.shelf).collect();
                    let kinds: Vec<&str> = only.kinds.iter().map(String::as_str).collect();
                    let models: Vec<&dyn Model> = models.iter().map(|model| &**model).collect();
                    let question = Question {
                        text: &find.text,
                        kinds: &kinds,
                        from: only.from,
                        until: only.until,
                        with: &only.with,
                        without: &without,
                        without_sources: &own_words,
                        except: &except,
                        skip,
                        most,
                        is_long: find.is_long,
                        suggested: &suggested,
                        is_typing: find.is_typing,
                        is_newest_first: find.is_newest_first,
                    };
                    let hits = match search(&shelves, &question, &models) {
                        Err(SearchError::Model(why)) => {
                            tracing::warn!("Searching only for words, because the embedding model failed: {why}");
                            search(&shelves, &question, &[])
                        }
                        hits => hits,
                    };
                    hits.map(|hits| (hits.hits, hits.total))
                })
                .await??
            };
            let wanted = hits.len();
            skip += wanted;
            let there = self.still_there(reader, audiences, hits).await;
            let gone = wanted - there.len();
            all.extend(there);
            if n == 3 || gone == 0 || all.len() >= most || skip >= total {
                return Ok((all, total.saturating_sub(gone)));
            }
        }
        unreachable!("the loop returns")
    }

    /// What counts for each of these ids: what is connected with it, and the folders in a folder.
    async fn with(&self, audiences: &[Audience], ids: &[Uuid]) -> Vec<Vec<Uuid>> {
        let sources = self.sources();
        let ask = || sources.iter().flat_map(|source| audiences.iter().map(move |audience| (source, *audience)));
        let all = |answers: Vec<anyhow::Result<Vec<Uuid>>>| {
            let answers = answers.into_iter().filter_map(|answer| {
                answer.inspect_err(|error| tracing::error!("Cannot say what belongs to something: {error:#}")).ok()
            });
            answers.flatten().collect::<Vec<Uuid>>()
        };
        let mut with = Vec::with_capacity(ids.len());
        for id in ids {
            let connected = ask().map(|(source, audience)| source.connected(audience, *id));
            let mut any = vec![*id];
            any.extend(all(join_all(connected).await));
            let inside = all(join_all(ask().map(|(source, audience)| source.inside(audience, &any))).await);
            any.extend(inside);
            with.push(any);
        }
        with
    }

    /// Asks those who can look at more than words.
    async fn look_for(&self, audiences: &[Audience], text: &str, only: &Only) -> Vec<(usize, Key, f32)> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let sources = self.sources();
        let asked = sources.iter().flat_map(|source| {
            audiences.iter().enumerate().map(move |(shelf, audience)| async move {
                match source.look_for(*audience, text, only).await {
                    Ok(found) => found.into_iter().map(|(id, fit)| (shelf, Key::new(source.name(), id), fit)).collect(),
                    Err(error) => {
                        tracing::error!("Looking for something in {} failed: {error:#}", source.name());
                        Vec::new()
                    }
                }
            })
        });
        join_all(asked).await.concat()
    }

    /// Leaves out what is not there any more, or not for this reader. If nobody can say, it is not shown.
    async fn still_there(&self, reader: &Reader, audiences: &[Audience], hits: Vec<Hit>) -> Vec<Hit> {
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
                        // Nobody touched them just now, so it only takes a note.
                        let name = source.name();
                        self.note(audiences[shelf], |pending| {
                            pending.soon.extend(gone.into_iter().map(|id| (name, id)));
                        });
                    }
                    Some(((shelf, name), read::shown(reader, &*source, audiences[shelf], there).await))
                }
                Err(error) => {
                    tracing::error!("Nobody knows whether something from {name} is still there: {error:#}");
                    None
                }
            }
        });
        let there: HashMap<_, _> = join_all(asked).await.into_iter().flatten().collect();
        let is_there = |hit: &Hit| {
            there.get(&(hit.shelf, hit.key.source.to_string())).is_some_and(|there| there.contains(&hit.key.id))
        };
        hits.into_iter().filter(is_there).collect()
    }
}

/// Whether all of these people can open this shelf, which is not the one of the family.
fn may_see(who: protocol::Audience, shelf: Audience) -> bool {
    match who {
        protocol::Audience::Home => false,
        protocol::Audience::Circle(id) => shelf == Audience::Own(id),
        protocol::Audience::Private => true,
    }
}

/// How this reader calls one of their shelves. Circles are the ones that the reader did not name.
fn called(reader: &Reader, shelf: Audience) -> protocol::Audience {
    match shelf {
        Audience::Home => protocol::Audience::Home,
        own if reader.audiences().contains(&own) => protocol::Audience::Private,
        Audience::Own(circle) => protocol::Audience::Circle(circle),
    }
}

/// The text with this between its lines, and where the marks are in it then.
fn on_one_line(text: &str, marks: Vec<Range<usize>>, between: &str) -> (String, Vec<(u32, u32)>) {
    let moved = |at: usize| (at + text[..at].matches('\n').count() * (between.len() - 1)) as u32;
    (text.replace('\n', between), marks.into_iter().map(|mark| (moved(mark.start), moved(mark.end))).collect())
}

fn found(hit: Hit, reader: &Reader, audiences: &[Audience]) -> Found {
    let audience = called(reader, audiences[hit.shelf]);
    // Each line of what the database says is about something else.
    let between = if hit.key.source == HomeSource::NAME { " · " } else { " " };
    let (text, marks) = on_one_line(&hit.part.text, hit.marks, between);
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
        text,
        marks,
        audience,
        private: hit.labels.iter().any(|label| label == PRIVATE),
        score: hit.score,
    }
}

#[cfg(test)]
mod tests {
    use super::on_one_line;

    #[test]
    fn marks_stay_at_their_words() {
        let text = "birthday: 30 May\nattends Judo\nattends Dentist";
        let from = text.find("Dentist").unwrap();
        let (line, marks) = on_one_line(text, vec![from..from + 7], " · ");
        assert_eq!(line, "birthday: 30 May · attends Judo · attends Dentist");
        let (from, to) = marks[0];
        assert_eq!(&line[from as usize..to as usize], "Dentist");
    }
}
