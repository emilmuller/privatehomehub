//! The models that help the search: one that knows what texts mean, and one that puts the best hits in a better order.
//!
//! The first runs on the hub itself, unless the owner chooses another one. The second is off, because a good one needs a
//! graphics card and the others make the order worse. Both can run on another computer at home, and only there: the search
//! reads everything that people have in the hub, also their private mail, and none of it leaves the house for that.
//!
//! The search never waits for any of this. Without a model it finds words, and when another one is chosen, the one before
//! it answers until everything is read.

mod routes;
mod server;
mod store;
mod trial;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use hub_ai::Client;
use hub_index::Index;
use hub_meaning::{Kind, Local, MeaningError};
use hub_protocol::search::{EmbeddingModel, ModelServer, SearchModels, SearchStage, SearchStatus};
use hub_safe::Safe;
use hub_search::Model;
use tokio::sync::Notify;
use url::Url;

pub use routes::router;

use server::{Embedder, Reranker, endpoint, explain, name_of};
use store::{Chosen, Embedding, Store};

const MINUTE: Duration = Duration::from_secs(60);

/// How long a model stays in memory when nobody searches and nothing is new.
const UNUSED: Duration = Duration::from_secs(10 * 60);

/// The first pause after a download that did not work, and the longest.
const PAUSES: (Duration, Duration) = (Duration::from_secs(10), Duration::from_secs(60 * 60));

pub struct Setup {
    /// Where the hub writes down what the owner has chosen.
    pub file: PathBuf,
    /// Where the hub keeps models that it runs itself.
    pub folder: PathBuf,
    /// Whether it may run any.
    pub runs_models: bool,
    pub safe: Safe,
    pub index: Index,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Models(Arc<Inner>);

struct Inner {
    store: Store,
    folder: PathBuf,
    runs_models: bool,
    index: Index,
    ai: Client,
    /// Only one change at a time.
    changing: tokio::sync::Mutex<()>,
    changed: Notify,
    now: Mutex<Now>,
}

/// What is in use.
#[derive(Default)]
struct Now {
    /// Those that run here, loaded or not.
    local: Vec<Local>,
    is_open: bool,
    embedder: Option<Arc<Embedder>>,
    reranker: Option<Arc<Reranker>>,
    /// Why the model is not there yet.
    problem: Option<String>,
}

fn kind_of(model: &EmbeddingModel) -> Option<&'static Kind> {
    match model {
        EmbeddingModel::Small => Some(&hub_meaning::SMALL),
        EmbeddingModel::Large => Some(&hub_meaning::STRONG),
        EmbeddingModel::Off | EmbeddingModel::Server(_) => None,
    }
}

/// What the model is called in the index.
fn name(model: &EmbeddingModel) -> Option<String> {
    match model {
        EmbeddingModel::Server(server) => Some(name_of(server)),
        other => kind_of(other).map(|kind| kind.name.to_owned()),
    }
}

impl Models {
    pub fn open(setup: Setup) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(Inner {
            store: Store::open(setup.file, setup.safe)?,
            folder: setup.folder,
            runs_models: setup.runs_models,
            index: setup.index,
            ai: Client::default(),
            changing: Default::default(),
            changed: Notify::new(),
            now: Mutex::default(),
        })))
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives the search what the owner has chosen, for as long as the hub runs.
    pub async fn work(self) {
        loop {
            tokio::select! {
                () = self.use_chosen() => {}
                () = self.0.changed.notified() => {}
            }
        }
    }

    async fn use_chosen(&self) {
        let chosen = self.0.store.get();
        let reranker = chosen.reranker.clone().map(|server| Arc::new(Reranker::new(self.0.ai.clone(), server)));
        self.0.index.rerank_with(reranker.clone().map(|reranker| reranker as Arc<dyn hub_index::Reranker>));
        {
            let mut now = self.now();
            *now = Now { local: std::mem::take(&mut now.local), reranker: reranker.clone(), ..Now::default() };
        }
        let mut before = match &chosen.before {
            // It was in use, so it is here. If not, only words are found for a while.
            Some(before) => self.open_model(before).await.unwrap_or_default(),
            None => None,
        };
        self.0.index.read_with(None, before.clone());

        let mut pause = PAUSES.0;
        let model = loop {
            match self.open_model(&chosen.embedding).await {
                Ok(model) => break model,
                Err(error) => {
                    tracing::warn!("The embedding model for the search is not here yet: {error}");
                    self.now().problem = Some(match error {
                        MeaningError::Missing(hub_models::ModelError::Download(_)) => {
                            "Couldn't download the model. Check the hub's internet connection.".into()
                        }
                        other => format!("Couldn't load the model: {other}"),
                    });
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(PAUSES.1);
                }
            }
        };
        self.0.index.read_with(model.clone(), before.clone());
        let is_used = |local: &Local| {
            let names = [&model, &before].into_iter().flatten().map(|model| model.name());
            names.into_iter().any(|name| name == local.kind().name)
        };
        {
            let mut now = self.now();
            now.problem = None;
            now.is_open = true;
            now.local.retain(is_used);
        }
        loop {
            tokio::time::sleep(MINUTE).await;
            let (local, embedder) = {
                let now = self.now();
                (now.local.clone(), now.embedder.clone())
            };
            local.iter().for_each(|local| local.release(UNUSED));
            if let Some(embedder) = embedder {
                embedder.check().await;
            }
            if let Some(reranker) = &reranker {
                reranker.check().await;
            }
            if before.is_some() && self.0.index.progress().await.is_ok_and(|(left, _)| left == 0) {
                before = None;
                self.0.index.read_with(model.clone(), None);
                self.now().local.retain(|local| model.as_ref().is_some_and(|it| it.name() == local.kind().name));
                let _changing = self.0.changing.lock().await;
                let chosen = Chosen { before: None, ..self.0.store.get() };
                if let Err(error) = self.0.store.put(chosen) {
                    tracing::warn!("The hub could not write down that a model is done: {error}");
                }
            }
        }
    }

    /// `None` if the search is to do without one.
    async fn open_model(&self, embedding: &Embedding) -> Result<Option<Arc<dyn Model>>, MeaningError> {
        if let EmbeddingModel::Server(server) = &embedding.model {
            let embedder = Arc::new(Embedder::new(self.0.ai.clone(), server.clone(), embedding.range));
            self.now().embedder = Some(embedder.clone());
            return Ok(Some(embedder));
        }
        let Some(kind) = kind_of(&embedding.model).filter(|_| self.0.runs_models) else { return Ok(None) };
        let known = self.now().local.iter().find(|local| local.kind().name == kind.name).cloned();
        let local = match known {
            Some(local) => local,
            None => {
                let local = Local::open(kind, &self.0.folder).await?;
                self.now().local.push(local.clone());
                local
            }
        };
        Ok(Some(Arc::new(local)))
    }

    pub async fn status(&self) -> SearchStatus {
        let chosen = self.0.store.get();
        let kind = kind_of(&chosen.embedding.model);
        let is_off = match kind {
            Some(_) => !self.0.runs_models,
            None => chosen.embedding.model == EmbeddingModel::Off,
        };
        let (is_open, problem, reranker_problem) = {
            let now = self.now();
            let problem = now.problem.clone().or_else(|| now.embedder.as_ref()?.problem());
            (now.is_open, problem, now.reranker.as_ref().and_then(|reranker| reranker.problem()))
        };
        let stage = if is_off {
            SearchStage::Off
        } else if let Some(kind) = kind.filter(|_| !is_open) {
            SearchStage::Downloading(kind.downloaded(&self.0.folder).await)
        } else {
            match self.0.index.progress().await {
                Ok((0, _)) => SearchStage::Ready,
                Ok((left, total)) => SearchStage::Indexing { done: total - left, total },
                Err(error) => {
                    tracing::error!("Nobody knows how far the search is: {error:#}");
                    SearchStage::Ready
                }
            }
        };
        SearchStatus { models: chosen.shown(), stage, problem, reranker_problem }
    }

    /// Uses these from now on. A model on another computer is tried first, and the error says what is wrong with it.
    pub async fn change(&self, new: SearchModels) -> Result<(), String> {
        let _changing = self.0.changing.lock().await;
        let old = self.0.store.get();
        let embedding = match new.embedding {
            EmbeddingModel::Server(server) => {
                let server = self.at_home(server)?;
                if server.model.is_empty() {
                    return Err("Choose a model.".into());
                }
                let model = EmbeddingModel::Server(server.clone());
                if model == old.embedding.model {
                    old.embedding.clone()
                } else {
                    let embedder = Embedder::new(self.0.ai.clone(), server.clone(), (0.0, 1.0));
                    Embedding { model, range: trial::range_of(&server, &embedder).await? }
                }
            }
            model => Embedding { model, range: Default::default() },
        };
        let reranker = match new.reranker {
            Some(server) => {
                let server = self.at_home(server)?;
                if server.model.is_empty() {
                    return Err("Choose a model.".into());
                }
                if old.reranker.as_ref() != Some(&server) {
                    trial::try_reranker(&server, &Reranker::new(self.0.ai.clone(), server.clone())).await?;
                }
                Some(server)
            }
            None => None,
        };
        // If the last change is not done yet, the one from before that goes on answering.
        let before = old.before.clone().unwrap_or(old.embedding.clone());
        let is_needed = name(&embedding.model).is_some() && name(&before.model) != name(&embedding.model);
        let before = Some(before).filter(|before| is_needed && before.model != EmbeddingModel::Off);
        let chosen = Chosen { embedding, before, reranker };
        if chosen != old {
            self.0.store.put(chosen).map_err(|error| format!("Couldn't save the settings: {error}"))?;
            self.0.changed.notify_one();
        }
        Ok(())
    }

    /// The names of the models that a program at home has.
    pub async fn offers(&self, server: ModelServer) -> Result<Vec<String>, String> {
        let server = self.at_home(server)?;
        let offers = self.0.ai.models(&endpoint(&server)).await.map_err(|error| explain(&server, &error))?;
        Ok(offers.into_iter().map(|offer| offer.name).collect())
    }

    /// The server as it is asked, if it may be.
    fn at_home(&self, server: ModelServer) -> Result<ModelServer, String> {
        let address =
            with_path(&server.address).ok_or("Enter a valid address, such as http://192.168.1.20:11434/v1.")?;
        let key = server.key.map(|key| key.trim().to_owned()).filter(|key| !key.is_empty());
        let key = key.or_else(|| self.0.store.key_for(&address).filter(|_| server.has_key));
        let server = ModelServer { address, model: server.model.trim().into(), has_key: key.is_some(), key };
        if !endpoint(&server).is_at_home() {
            return Err(
                "Choose a server on your home network. The search reads private mail and messages, so its models \
                        can't run anywhere else."
                    .into(),
            );
        }
        Ok(server)
    }
}

/// People type what they know of an address.
fn with_path(address: &str) -> Option<String> {
    let address = address.trim().trim_end_matches('/');
    let address = if address.contains("://") { address.to_owned() } else { format!("http://{address}") };
    let url = Url::parse(&address).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host())?;
    Some(if url.path() == "/" { format!("{address}/v1") } else { address })
}

#[cfg(test)]
mod tests {
    use super::with_path;

    #[test]
    fn addresses_are_completed() {
        for (typed, meant) in [
            ("192.168.1.20:11434", Some("http://192.168.1.20:11434/v1")),
            (" http://basement:8080/ ", Some("http://basement:8080/v1")),
            ("http://basement:8080/llama/v1/", Some("http://basement:8080/llama/v1")),
            ("localhost:1234/v1", Some("http://localhost:1234/v1")),
            ("ftp://basement", None),
            ("", None),
        ] {
            assert_eq!(with_path(typed).as_deref(), meant, "{typed}");
        }
    }
}
