//! What happens in the background: taking in what has changed, reading what it means, and tidying up.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{StreamExt, stream};
use hub_live::{Live, To};
use hub_search::Key;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{Audience, Change, HomeSource, Index, News, PATIENCE, Place, lock};

/// How many things are read in one go.
const AT_ONCE: usize = 100;

/// After something went wrong. Databases are closed for a moment while a restore point is made, for instance.
const AGAIN: Duration = Duration::from_secs(5);

/// Everything is compared this often even if nobody said that anything has changed.
const NIGHT: Duration = Duration::from_secs(24 * 60 * 60);

/// What is gone cannot be found any more at once. Its words leave the disk with the next tidying, which writes a large
/// part of the index again.
const BETWEEN_TIDYING: Duration = Duration::from_secs(60 * 60);
const MINUTE: Duration = Duration::from_secs(60);

/// What the shelf of one audience has to catch up with.
#[derive(Default)]
pub struct Pending {
    /// Somebody has just changed these.
    pub soon: BTreeSet<(&'static str, Uuid)>,
    /// Some of those are being read right now.
    pub is_reading_soon: bool,
    /// These sources have to say what they have.
    pub compare: BTreeSet<&'static str>,
    /// What came out of that, in the order in which the source told about it.
    pub later: VecDeque<(&'static str, Uuid)>,
}

impl Pending {
    /// Whether an answer would be behind.
    fn has_news(&self) -> bool {
        self.is_reading_soon || !self.soon.is_empty()
    }

    fn is_empty(&self) -> bool {
        !self.has_news() && self.compare.is_empty() && self.later.is_empty()
    }
}

enum Step {
    Read {
        things: Vec<(&'static str, Uuid)>,
        /// Whether somebody has just changed them.
        is_news: bool,
    },
    Compare(&'static str),
}

impl Index {
    /// Keeps the index up to date for as long as the hub runs. `audiences` are all there were when it started.
    pub async fn work(self, audiences: Vec<Audience>, live: Live) {
        // Listening comes first, or something would get lost in between.
        let rows = live.listen_to_rows();
        // After a crash it begins again, and more of them can be there by then.
        let known: HashSet<Audience> = lock(&self.0.places).keys().copied().chain(audiences).collect();
        for audience in known {
            self.look_at_everything_again(audience);
        }
        tokio::join!(self.take_in(), self.read_meanings(), self.tidy(), self.hear_of_rows(rows), async {
            loop {
                tokio::time::sleep(NIGHT).await;
                let known: Vec<Audience> = lock(&self.0.places).keys().copied().collect();
                known.into_iter().for_each(|audience| self.look_at_everything_again(audience));
            }
        });
    }

    pub(crate) fn look_at_everything_again(&self, audience: Audience) {
        for source in self.sources() {
            self.look_again(source.name(), audience);
        }
    }

    /// Takes the shelves away that belong to nobody in `audiences`, because their accounts are gone. Only before anybody can
    /// get an account.
    pub async fn take_away_others(&self, audiences: &[Audience]) {
        if let Err(error) = self.try_to_take_away_others(audiences).await {
            tracing::error!("Shelves that nobody needs any more could not be taken away: {error:#}");
        }
    }

    async fn try_to_take_away_others(&self, audiences: &[Audience]) -> std::io::Result<()> {
        let known: HashSet<_> = audiences.iter().map(|audience| self.folder_of(*audience)).collect();
        let mut folders = match tokio::fs::read_dir(&self.0.folder).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            folders => folders?,
        };
        while let Some(folder) = folders.next_entry().await? {
            if !known.contains(&folder.path()) {
                tokio::fs::remove_dir_all(folder.path()).await?;
            }
        }
        Ok(())
    }

    async fn hear_of_rows(&self, mut rows: hub_live::RowNews) {
        loop {
            let Ok(rows) = rows.next().await else {
                let known: Vec<Audience> = lock(&self.0.places).keys().copied().collect();
                known.into_iter().for_each(|audience| self.look_at_everything_again(audience));
                continue;
            };
            let audience = match rows.of {
                To::Everyone => Audience::Home,
                To::User(user) => Audience::Own(user),
            };
            match rows.ids {
                Some(ids) => {
                    let mut waiting = Vec::new();
                    let rows: Vec<Uuid> = {
                        let mut marks = lock(&self.0.marks);
                        let mut is_mark = |id| marks.remove(id).map(|waits| waiting.push(waits)).is_some();
                        ids.iter().filter(|id| !is_mark(id)).copied().collect()
                    };
                    if !rows.is_empty() {
                        self.changed(HomeSource::NAME, audience, rows);
                    }
                    // Whoever has given up does not hear it.
                    waiting.into_iter().for_each(|waits| _ = waits.send(()));
                }
                // The database is another one now, and other sources may have something in there too.
                None => self.look_at_everything_again(audience),
            }
        }
    }

    async fn take_in(&self) {
        let mut last = None;
        loop {
            let busy: Vec<Audience> = {
                let mut pending = lock(&self.0.pending);
                pending.retain(|_, pending| !pending.is_empty());
                pending.keys().copied().collect()
            };
            if busy.is_empty() {
                self.0.news.notified().await;
                continue;
            }
            let mut error = None;
            // One step each, so that nobody waits until the mail of somebody else is in.
            for audience in busy {
                if let Err(wrong) = self.step(audience, false).await {
                    error = Some(format!("{wrong:#}"));
                }
            }
            if let Some(error) = &error {
                if last.as_ref() != Some(error) {
                    tracing::error!("Something could not be made findable: {error}");
                }
                tokio::time::sleep(AGAIN).await;
            }
            last = error;
        }
    }

    /// Before an answer: what somebody has just changed, as long as it does not take long.
    pub(crate) async fn catch_up_quickly(&self, audiences: &[Audience]) {
        self.catch_up(audiences, PATIENCE).await;
    }

    /// Waits until everything that has changed before can be found, or until this much time has passed.
    pub async fn catch_up(&self, audiences: &[Audience], patience: Duration) {
        let (this, audiences) = (self.clone(), audiences.to_vec());
        // It goes on if the answer does not wait for it, because what is noted down must not get lost.
        let caught_up = tokio::spawn(async move {
            this.hear_everything(&audiences, patience).await;
            for audience in audiences {
                let has_news = || lock(&this.0.pending).get(&audience).is_some_and(Pending::has_news);
                while has_news() && this.step(audience, true).await.unwrap_or(false) {}
            }
        });
        let _ = tokio::time::timeout(patience, caught_up).await;
    }

    /// Waits for the news that is still on its way.
    async fn hear_everything(&self, audiences: &[Audience], patience: Duration) {
        let sources = self.sources();
        let all = sources.iter().flat_map(|source| audiences.iter().map(move |audience| (source, *audience)));
        let heard = all.map(|(source, audience)| async move {
            let mark = Uuid::now_v7();
            let (arrived, waits) = oneshot::channel();
            lock(&self.0.marks).insert(mark, arrived);
            let heard = async {
                if source.send_mark(audience, mark).await? {
                    waits.await?;
                }
                anyhow::Ok(())
            };
            // Without it, the answer is only a moment behind.
            if let Ok(Err(error)) = tokio::time::timeout(patience, heard).await {
                tracing::debug!("Not waiting for news from {}: {error:#}", source.name());
            }
            lock(&self.0.marks).remove(&mark);
        });
        futures::future::join_all(heard).await;
    }

    /// Does the next thing for this audience, and says whether there was one.
    async fn step(&self, audience: Audience, only_soon: bool) -> anyhow::Result<bool> {
        let place = self.place(audience).await?;
        let _turn = place.turn.lock().await;
        let step = {
            let mut pending = lock(&self.0.pending);
            let Some(pending) = pending.get_mut(&audience) else { return Ok(false) };
            if !pending.soon.is_empty() {
                pending.is_reading_soon = true;
                let rest = pending.soon.iter().nth(AT_ONCE).copied();
                let rest = rest.map_or_else(BTreeSet::new, |rest| pending.soon.split_off(&rest));
                let things = std::mem::replace(&mut pending.soon, rest).into_iter().collect();
                Step::Read { things, is_news: true }
            } else if only_soon {
                return Ok(false);
            } else if let Some(source) = pending.compare.pop_first() {
                Step::Compare(source)
            } else if !pending.later.is_empty() {
                let some = pending.later.len().min(AT_ONCE);
                Step::Read { things: pending.later.drain(..some).collect(), is_news: false }
            } else {
                return Ok(false);
            }
        };
        let done = match &step {
            Step::Read { things, is_news } => self.read(&place, audience, things, *is_news).await,
            Step::Compare(source) => self.compare(&place, audience, source).await,
        };
        let mut pending = lock(&self.0.pending);
        // Nobody else reads while it is our turn.
        pending.entry(audience).or_default().is_reading_soon = false;
        if done.is_err() {
            let pending = pending.entry(audience).or_default();
            match step {
                // Behind the others, in case it is one of these that cannot be read.
                Step::Read { things, .. } => pending.later.extend(things),
                Step::Compare(source) => _ = pending.compare.insert(source),
            }
        }
        done.map(|()| true)
    }

    async fn read(
        &self,
        place: &Arc<Place>,
        audience: Audience,
        things: &[(&'static str, Uuid)],
        is_news: bool,
    ) -> anyhow::Result<()> {
        // Looking up what was there before is only worth it if somebody listens.
        let is_news = is_news && self.0.heard.receiver_count() > 0;
        let mut by_source: HashMap<&'static str, Vec<Uuid>> = HashMap::new();
        for (source, id) in things {
            by_source.entry(source).or_default().push(*id);
        }
        for (name, ids) in by_source {
            let Some(source) = self.source(name) else { continue };
            let mut things = source.read(audience, &ids).await?;
            things.iter_mut().for_each(|thing| self.label(audience, thing));
            let place = place.clone();
            let (known, changes) = tokio::task::spawn_blocking(move || {
                let there: HashSet<Uuid> = things.iter().map(|thing| thing.key.id).collect();
                let mut known = Vec::new();
                let mut different = Vec::new();
                let mut changes = Vec::new();
                for thing in things {
                    let version = place.shelf.version(&thing.key)?;
                    if version != Some(thing.version) {
                        if is_news {
                            changes.push(Change::of(&thing, &place.shelf, version.is_some())?);
                        }
                        known.extend(version.map(|_| thing.key.id));
                        different.push(thing);
                    }
                }
                let mut gone = Vec::new();
                for id in ids.into_iter().filter(|id| !there.contains(id)) {
                    let key = Key::new(name, id);
                    if place.shelf.version(&key)?.is_some() {
                        if is_news {
                            changes.extend(Change::end_of(&key, &place.shelf)?);
                        }
                        known.push(id);
                        gone.push(key);
                    }
                }
                if !different.is_empty() || !gone.is_empty() {
                    place.shelf.change(&different, &gone)?;
                }
                anyhow::Ok((known, changes))
            })
            .await??;
            let changes: Vec<Change> = changes.into_iter().filter_map(Change::for_all_ears).collect();
            if !changes.is_empty() {
                let _ = self.0.heard.send(News { audience, changes: changes.into() });
            }
            // They were here before, so others may still call them by their old name.
            if !known.is_empty() {
                let others = source.mention(audience, &known).await?;
                self.note(audience, |pending| pending.later.extend(others.into_iter().map(|id| (name, id))));
            }
        }
        self.0.unread.notify_one();
        Ok(())
    }

    async fn compare(&self, place: &Arc<Place>, audience: Audience, name: &'static str) -> anyhow::Result<()> {
        let Some(source) = self.source(name) else { return Ok(()) };
        let there = source.list(audience).await?;
        let place = place.clone();
        let different = tokio::task::spawn_blocking(move || {
            let mut known = place.shelf.known(name)?;
            let is_different = |(id, version): &(Uuid, u64)| known.remove(id) != Some(*version);
            let different: Vec<_> = there.into_iter().filter(is_different).map(|(id, _)| (name, id)).collect();
            // Those that nobody told about are gone.
            let gone: Vec<Key> = known.into_keys().map(|id| Key::new(name, id)).collect();
            for gone in gone.chunks(1000) {
                place.shelf.change(&[], gone)?;
            }
            anyhow::Ok(different)
        })
        .await??;
        if let Some(pending) = lock(&self.0.pending).get_mut(&audience) {
            pending.later.extend(different);
        }
        Ok(())
    }

    /// Lets the model read whatever it has not read yet, at half of the speed that it could.
    async fn read_meanings(&self) {
        let mut last = None;
        loop {
            let places: Vec<Arc<Place>> = lock(&self.0.places).values().cloned().collect();
            let mut left = false;
            let mut error = None;
            if let Some(model) = self.reading() {
                for place in places {
                    let model = model.clone();
                    let began = Instant::now();
                    let read = tokio::task::spawn_blocking(move || place.shelf.read_some(&*model)).await;
                    match read {
                        Ok(Ok(waiting)) => left |= waiting > 0,
                        Ok(Err(wrong)) => error = Some(wrong.to_string()),
                        Err(wrong) => error = Some(wrong.to_string()),
                    }
                    tokio::time::sleep(began.elapsed()).await;
                }
            }
            if let Some(error) = error.as_ref().filter(|error| last.as_ref() != Some(*error)) {
                tracing::error!("The model for the search does not work, so only words are found: {error}");
            }
            if error.is_some() {
                tokio::time::sleep(MINUTE).await;
            } else if !left {
                self.0.unread.notified().await;
            }
            last = error;
        }
    }

    async fn tidy(&self) {
        let mut tidied: HashMap<Audience, Instant> = HashMap::new();
        loop {
            tokio::time::sleep(MINUTE).await;
            let places: Vec<_> = lock(&self.0.places).iter().map(|(of, place)| (*of, place.clone())).collect();
            let quiet = |audience: &Audience| lock(&self.0.pending).get(audience).is_none_or(Pending::is_empty);
            let due = |audience: &Audience| tidied.get(audience).is_none_or(|last| last.elapsed() > BETWEEN_TIDYING);
            let due: Vec<_> = places.into_iter().filter(|(audience, _)| quiet(audience) && due(audience)).collect();
            stream::iter(due)
                .for_each(|(audience, place)| {
                    tidied.insert(audience, Instant::now());
                    async move {
                        let _turn = place.turn.lock().await;
                        let shelf = place.clone();
                        let done = tokio::task::spawn_blocking(move || {
                            let tidied = shelf.shelf.tidy();
                            shelf.shelf.rest();
                            tidied
                        });
                        if let Ok(Err(error)) = done.await {
                            tracing::error!("An index could not be tidied: {error}");
                        }
                    }
                })
                .await;
        }
    }
}
