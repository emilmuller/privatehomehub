use std::{
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use hub_protocol::search::{EmbeddingModel, ModelServer, SearchModels};
use hub_safe::{Safe, write_file};
use hub_search::Center;
use serde::{Deserialize, Serialize};

/// What the secrets of this crate begin with in the safe.
const IN_SAFE: &str = "search/";

/// What the owner has chosen, and what the hub has to remember about it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    pub embedding: Embedding,
    /// Answers until the other one has read everything.
    pub before: Option<Embedding>,
    pub reranker: Option<ModelServer>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Embedding {
    pub model: EmbeddingModel,
    /// The hub finds it out once, before it uses a model.
    pub center: Option<Center>,
}

impl Chosen {
    fn servers(&mut self) -> impl Iterator<Item = &mut ModelServer> {
        let embeddings = [Some(&mut self.embedding), self.before.as_mut()].into_iter().flatten();
        let servers = embeddings.filter_map(|embedding| match &mut embedding.model {
            EmbeddingModel::Server(server) => Some(server),
            _ => None,
        });
        servers.chain(self.reranker.as_mut())
    }

    /// Without the keys.
    pub fn shown(&self) -> SearchModels {
        let mut shown = self.clone();
        shown.servers().for_each(|server| server.has_key = server.key.take().is_some());
        SearchModels { embedding: shown.embedding.model, reranker: shown.reranker }
    }
}

/// Keeps it in a file of its own, with the keys in the safe.
pub struct Store {
    file: PathBuf,
    safe: Safe,
    now: Mutex<Chosen>,
}

/// Contains the address, because a key only ever goes to the one it was entered for.
fn in_safe(server: &ModelServer) -> String {
    format!("{IN_SAFE}{}", server.address)
}

impl Store {
    pub fn open(file: PathBuf, safe: Safe) -> anyhow::Result<Self> {
        let mut now: Chosen = match std::fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json)
                .map_err(|error| anyhow::anyhow!("{} is damaged: {error}", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Chosen::default(),
            Err(error) => return Err(error.into()),
        };
        for server in now.servers().filter(|server| server.has_key) {
            match safe.get(&in_safe(server)) {
                Ok(key) => server.key = key.map(|key| key.to_string()),
                Err(error) => tracing::error!("There is no key for {} right now: {error}", server.address),
            }
        }
        Ok(Self { file, safe, now: Mutex::new(now) })
    }

    pub fn get(&self) -> Chosen {
        self.now.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The key that was entered for this address.
    pub fn key_for(&self, address: &str) -> Option<String> {
        self.get().servers().find(|server| server.address == address).and_then(|server| server.key.clone())
    }

    pub fn put(&self, mut new: Chosen) -> hub_safe::Result<()> {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        let mut written = new.clone();
        let mut keys = Vec::new();
        for server in written.servers() {
            server.has_key = false;
            if let Some(key) = server.key.take() {
                let name = in_safe(server);
                // The keys go first, so that there is never a server without its key.
                self.safe.put(&name, &key)?;
                server.has_key = true;
                keys.push(name);
            }
        }
        new.servers().for_each(|server| server.has_key = server.key.is_some());
        write_file(&self.file, &serde_json::to_vec_pretty(&written).map_err(std::io::Error::from)?)?;
        for old in self.safe.names(IN_SAFE).into_iter().filter(|name| !keys.contains(name)) {
            if let Err(error) = self.safe.remove(&old) {
                tracing::warn!("A key that nobody needs any more is still in the safe: {error}");
            }
        }
        *now = new;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_only_in_the_safe() {
        let place = tempfile::tempdir().unwrap();
        let recovery = hub_blobs::Key::generate().unwrap();
        let file = place.path().join("search.json");
        let open = || Store::open(file.clone(), Safe::open(place.path().join("safe"), &recovery).unwrap()).unwrap();
        let server = ModelServer {
            address: "http://basement:8080/v1".into(),
            model: "bge-reranker-v2-m3".into(),
            key: Some("very-secret".into()),
            has_key: false,
        };
        open().put(Chosen { reranker: Some(server.clone()), ..Chosen::default() }).unwrap();

        assert!(!std::fs::read_to_string(&file).unwrap().contains("very-secret"));
        let store = open();
        assert_eq!(store.key_for(&server.address).as_deref(), Some("very-secret"));
        assert_eq!(store.key_for("http://elsewhere:8080/v1"), None);
        let shown = store.get().shown().reranker.unwrap();
        assert!(shown.has_key && shown.key.is_none());

        store.put(Chosen::default()).unwrap();
        assert_eq!(open().get(), Chosen::default());
        assert!(store.safe.names(IN_SAFE).is_empty());
    }
}
