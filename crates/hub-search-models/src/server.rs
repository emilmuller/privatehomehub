//! Models that a program at home runs, such as llama.cpp, Ollama, LM Studio or vLLM. They all speak the same language.

use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use hub_ai::{Client, Endpoint, Error, Protocol};
use hub_protocol::search::ModelServer;
use hub_search::SearchError;
use tokio::{runtime::Handle, time::timeout};

/// Whoever searches waits no longer than this for a model. Then only words are found, or the order stays as it is.
pub const PATIENCE: Duration = Duration::from_secs(2);

/// After a failure, nobody waits for the model again for this long.
const REST: Duration = Duration::from_secs(10);

/// Programs take a model out of memory when nobody has used it for some minutes.
const FORGOTTEN: Duration = Duration::from_secs(60);

/// No model has less room than this many bytes.
const SHORTEST: usize = 400;

pub fn endpoint(server: &ModelServer) -> Endpoint {
    Endpoint { protocol: Protocol::OpenAiChat, base_url: Some(server.address.clone()), api_key: server.key.clone() }
}

/// What went wrong, in words for the owner.
pub fn explain(server: &ModelServer, error: &Error) -> String {
    let address = &server.address;
    match error {
        Error::Unreachable(_) => format!("Can't connect to {address}. Check that the program is running."),
        Error::NotAllowed(_) => format!("{address} didn't accept the API key."),
        Error::Rejected(why) | Error::Unavailable { message: why, .. } => format!("{address} returned an error: {why}"),
        other => format!("{address} returned an error: {other}"),
    }
}

/// How the last request went.
struct Health {
    failed: Mutex<Option<(Instant, String)>>,
    used: Mutex<Option<Instant>>,
}

fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Health {
    fn new() -> Self {
        Self { failed: Mutex::default(), used: Mutex::default() }
    }

    fn note<T>(&self, done: Result<T, String>) -> Result<T, String> {
        *lock(&self.failed) = done.as_ref().err().map(|why| (Instant::now(), why.clone()));
        *lock(&self.used) = Some(Instant::now());
        done
    }

    fn problem(&self) -> Option<String> {
        lock(&self.failed).as_ref().map(|(_, why)| why.clone())
    }

    /// For a question that somebody waits for.
    async fn ask<T>(&self, answer: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        if let Some((at, why)) = &*lock(&self.failed)
            && at.elapsed() < REST
        {
            return Err(why.clone());
        }
        let late = || Err(format!("The model didn't answer within {} seconds.", PATIENCE.as_secs()));
        self.note(timeout(PATIENCE, answer).await.unwrap_or_else(|_| late()))
    }
}

/// Reads texts for the search.
pub struct Embedder {
    ai: Client,
    server: ModelServer,
    /// Stored with everything it reads. The same model gives the same numbers wherever it runs.
    name: String,
    range: (f32, f32),
    health: Health,
    runtime: Handle,
}

/// What the model is called in the index.
pub fn name_of(server: &ModelServer) -> String {
    format!("server/{}", server.model)
}

impl Embedder {
    /// Has to be called where Tokio runs.
    pub fn new(ai: Client, server: ModelServer, range: (f32, f32)) -> Self {
        Self { ai, name: name_of(&server), server, range, health: Health::new(), runtime: Handle::current() }
    }

    pub fn problem(&self) -> Option<String> {
        self.health.problem()
    }

    /// Asks again if something was wrong, because nobody else may do it for a long time.
    pub async fn check(&self) {
        if self.problem().is_some() {
            let _ = self.health.note(self.embed(vec!["test".into()]).await);
        }
    }

    /// Texts that are too long for the model are read as far as it can.
    async fn embed(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
        let endpoint = endpoint(&self.server);
        let mut read = Vec::new();
        let mut waiting = vec![texts];
        while let Some(mut some) = waiting.pop() {
            match self.ai.embed(&endpoint, &self.server.model, &some).await {
                Ok(vectors) => read.extend(vectors),
                Err(Error::TooLong | Error::Rejected(_)) if some.len() > 1 => {
                    let rest = some.split_off(some.len() / 2);
                    waiting.extend([rest, some]);
                }
                Err(Error::TooLong) if some[0].len() > SHORTEST => {
                    let half = some[0].floor_char_boundary(some[0].len() / 2);
                    some[0].truncate(half);
                    waiting.push(some);
                }
                Err(error) => return Err(explain(&self.server, &error)),
            }
        }
        let width = read.first().map_or(0, Vec::len);
        if width == 0 || read.iter().any(|vector| vector.len() != width || vector.iter().any(|n| !n.is_finite())) {
            return Err(format!("{} returned vectors that can't be used.", self.server.address));
        }
        Ok(read)
    }

    pub async fn questions(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        self.embed(texts.iter().map(|text| format!("{}{text}", prompts(&self.server.model).0)).collect()).await
    }

    pub async fn texts(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        self.embed(texts.iter().map(|text| format!("{}{text}", prompts(&self.server.model).1)).collect()).await
    }
}

/// Blocks, so it must not be called where Tokio runs other things.
impl hub_search::Model for Embedder {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, texts: &[&str], is_question: bool) -> hub_search::Result<Vec<Vec<f32>>> {
        let read = self.runtime.block_on(async {
            if is_question {
                self.health.ask(self.questions(texts)).await
            } else {
                self.health.note(self.texts(texts).await)
            }
        });
        read.map_err(SearchError::Model)
    }

    fn range(&self) -> (f32, f32) {
        self.range
    }

    fn get_ready(&self) {
        let mut used = lock(&self.health.used);
        if used.is_none_or(|at| at.elapsed() > FORGOTTEN) {
            *used = Some(Instant::now());
            let (ai, server) = (self.ai.clone(), self.server.clone());
            self.runtime.spawn(async move {
                // The answer does not matter. The program loads the model for it.
                let _ = ai.embed(&endpoint(&server), &server.model, &["test".into()]).await;
            });
        }
    }
}

/// What a model wants to read before a question and before a text. The programs that run them know nothing about it, and
/// models find a good deal less without.
fn prompts(model: &str) -> (&'static str, &'static str) {
    const INSTRUCTION: &str =
        "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery: ";
    let model = model.to_lowercase();
    let is = |part: &str| model.contains(part);
    match () {
        () if is("qwen3") => (INSTRUCTION.trim_end(), ""),
        () if is("harrier") || is("e5-") && is("instruct") => (INSTRUCTION, ""),
        () if is("e5-") => ("query: ", "passage: "),
        () if is("embeddinggemma") || is("embedding-gemma") => {
            ("task: search result | query: ", "title: none | text: ")
        }
        () if is("nomic-embed") => ("search_query: ", "search_document: "),
        () if is("arctic-embed") => ("query: ", ""),
        () if is("mxbai-embed") || is("bge-") && is("-en") => {
            ("Represent this sentence for searching relevant passages: ", "")
        }
        () => ("", ""),
    }
}

/// Reads the best hits again.
pub struct Reranker {
    ai: Client,
    server: ModelServer,
    health: Health,
}

impl Reranker {
    pub fn new(ai: Client, server: ModelServer) -> Self {
        Self { ai, server, health: Health::new() }
    }

    pub fn problem(&self) -> Option<String> {
        self.health.problem()
    }

    /// Asks again if something was wrong, because nobody else may do it for a long time.
    pub async fn check(&self) {
        if self.problem().is_some() {
            let _ = self.health.note(self.rerank("test", &["test".into()]).await);
        }
    }

    pub async fn rerank(&self, question: &str, texts: &[String]) -> Result<Vec<f32>, String> {
        let scores = self.ai.rerank(&endpoint(&self.server), &self.server.model, question, texts).await;
        scores.map_err(|error| explain(&self.server, &error))
    }
}

impl hub_index::Reranker for Reranker {
    fn score<'a>(&'a self, question: &'a str, texts: &'a [String]) -> BoxFuture<'a, anyhow::Result<Vec<f32>>> {
        Box::pin(async { self.health.ask(self.rerank(question, texts)).await.map_err(anyhow::Error::msg) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_get_the_prompts_they_were_trained_with() {
        for (model, question) in [
            ("Qwen3-Embedding-4B-Q8_0.gguf", "Instruct: "),
            ("intfloat/multilingual-e5-small", "query: "),
            ("embeddinggemma-2:latest", "task: "),
            ("nomic-embed-text", "search_query: "),
            ("BAAI/bge-large-en-v1.5", "Represent "),
        ] {
            assert!(prompts(model).0.starts_with(question), "{model}");
        }
        assert_eq!(prompts("bge-m3"), ("", ""));
    }
}
