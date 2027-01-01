use std::time::Duration;

use futures::{StreamExt, TryStreamExt, stream};
use hub_files::{FilesError, Viewer};
use hub_protocol::{Audience, History, NewUpload, SameName};
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{
    AT_ONCE, Result, Sources, SourcesError, secret,
    service::{self, Service, Trouble},
    store::{self, Job, Waiting},
};

/// How often to ask for something new.
const MINUTES: i32 = 5;

/// How many to take up at a time.
const BATCH: i64 = 50;

/// Larger than any video, and small enough not to fill the disk if the other system goes mad.
const LARGEST: u64 = 200 << 30;

impl Sources {
    /// Brings over what is new, for as long as the hub runs.
    pub async fn work(self) {
        let mut minutes = tokio::time::interval(Duration::from_secs(60));
        let mut running = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = minutes.tick() => {}
                () = self.0.changed.notified() => {}
                Some(_) = running.join_next(), if !running.is_empty() => continue,
            }
            match self.0.store.due().await {
                Ok(jobs) => {
                    for job in jobs.into_iter().filter(|job| !self.rests(job.user_id)) {
                        if self.0.busy.lock().await.insert(job.id) {
                            running.spawn(self.clone().run(job));
                        }
                    }
                }
                Err(error) => tracing::error!("The connections to other systems have to wait: {error}"),
            }
        }
    }

    async fn run(self, job: Job) {
        let done = self.bring_all(&job).await;
        let trouble = match done {
            Ok(None) => None,
            Ok(Some(trouble)) => Some(trouble.to_string()),
            Err(error) => {
                tracing::error!("A connection to another system does not work: {error}");
                Some("Something went wrong on the hub".into())
            }
        };
        if let Err(error) = self.0.store.rest(&job, MINUTES, trouble.as_deref()).await {
            tracing::error!("A connection to another system cannot rest: {error}");
        }
        self.0.busy.lock().await.remove(&job.id);
        self.tell(job.user_id);
        self.0.changed.notify_one();
    }

    /// Returns what keeps it from going on, if there is anything.
    async fn bring_all(&self, job: &Job) -> Result<Option<Trouble>> {
        let Some(key) = self.0.safe.get(&secret(job.id))? else { return Ok(Some(Trouble::Key)) };
        let service = service::open(&self.0.http, store::service(&job.service)?, &job.address, &key);
        let viewer = self.0.files.viewer(job.user_id, job.person_id, false).await.map_err(in_words)?;

        // What was heard of before an interruption is still there. So this only asks for more.
        let (say, mut hear) = mpsc::channel(4);
        let cursor = if job.from_the_start { Value::Null } else { job.cursor.clone() };
        let note = async {
            while let Some(news) = hear.recv().await {
                self.0.store.take_down(job.id, news).await?;
                self.tell(job.user_id);
            }
            Ok::<_, SourcesError>(())
        };
        let (cursor, noted) = tokio::join!(service.look(cursor, say), note);
        noted?;
        match cursor {
            Ok(cursor) => self.0.store.looked(job.id, cursor, job.from_the_start).await?,
            Err(trouble) => return Ok(Some(trouble)),
        }

        loop {
            let waiting = self.0.store.waiting(job.id, BATCH).await?;
            if waiting.is_empty() {
                return Ok(None);
            }
            let mut stopped = None;
            let mut all =
                stream::iter(waiting).map(|one| self.take_care(job, &*service, &viewer, one)).buffer_unordered(AT_ONCE);
            while let Some(done) = all.next().await {
                if let Some(trouble) = done? {
                    stopped = Some(trouble);
                    break;
                }
            }
            drop(all);
            self.tell(job.user_id);
            if stopped.is_some() || self.rests(job.user_id) || !self.0.store.is_wanted(job.id).await? {
                return Ok(stopped);
            }
        }
    }

    /// Brings one, or passes on what is new about it. Returns trouble that all others would have too.
    async fn take_care(
        &self,
        job: &Job,
        service: &dyn Service,
        viewer: &Viewer,
        one: Waiting,
    ) -> Result<Option<Trouble>> {
        let _slot = self.0.slots.acquire().await;
        if self.rests(job.user_id) || !self.0.store.is_wanted(job.id).await? {
            return Ok(None);
        }
        let item = match self.bring(service, viewer, &one).await {
            Ok(item) => item,
            // One that makes the other system stumble must not keep all others from coming.
            Err(trouble) if trouble.is_for_all() && service.hello().await.is_err() => return Ok(Some(trouble)),
            Err(trouble) => {
                tracing::warn!("A photo from another system did not come over: {trouble}");
                self.0.store.failed(job.id, &one.theirs, &trouble.to_string()).await?;
                return Ok(None);
            }
        };
        self.0.store.arrived(job.id, &one, item).await?;
        self.tell(job.user_id);
        Ok(None)
    }

    async fn bring(&self, service: &dyn Service, viewer: &Viewer, one: &Waiting) -> Result<Option<Uuid>, Trouble> {
        let history = one.history();
        if let (Some(item), Some(said)) = (one.item, &one.said) {
            return match self.0.files.tell_more(viewer, item, said, &history).await {
                Ok(()) => Ok(Some(item)),
                Err(FilesError::NotFound) => Ok(None),
                Err(error) => Err(Trouble::Other(error.to_string())),
            };
        }
        let thing = &one.says;
        let Some(item) = self.fetch(service, viewer, &thing.file, &thing.name, history).await? else { return Ok(None) };
        for part in &thing.parts {
            let history = History { part_of: Some(item), is_complete: true, ..History::default() };
            self.fetch(service, viewer, &part.file, &part.name, history).await?;
        }
        Ok(Some(item))
    }

    async fn fetch(
        &self,
        service: &dyn Service,
        viewer: &Viewer,
        file: &str,
        name: &str,
        history: History,
    ) -> Result<Option<Uuid>, Trouble> {
        let content = service.content(file).await?;
        let new = NewUpload {
            space: Audience::Private,
            parent: None,
            name: name.into(),
            mime: content.mime,
            // More than this is refused.
            size: content.size.unwrap_or(LARGEST),
            content: Vec::new().into(),
            modified_at: history.taken_at,
            replaces: None,
            history: Some(history),
            unsorted: false,
            same_name: SameName::Both,
        };
        let mut arrived = 0;
        let expected = content.size;
        let bytes =
            content.bytes.map_err(|error| error.to_string()).chain(stream::once(async { Ok(Default::default()) }));
        let bytes = bytes.map(move |piece| {
            let piece = piece?;
            arrived += piece.len() as u64;
            // The empty one at the end.
            if piece.is_empty() && expected.is_some_and(|expected| arrived < expected) {
                return Err("The rest of it wasn't received".to_owned());
            }
            Ok(piece)
        });
        self.0.files.bring(viewer, new, bytes).await.map_err(|error| Trouble::Other(error.to_string()))
    }
}

fn in_words(error: FilesError) -> SourcesError {
    match error {
        FilesError::Database(error) => error.into(),
        other => SourcesError::Refused(other.to_string()),
    }
}
