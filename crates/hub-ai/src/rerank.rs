use serde_json::json;

use crate::{Endpoint, Error, Result, http::Http};

/// llama.cpp, vLLM and others have the same endpoint for this, which Cohere and Jina came up with.
pub async fn rerank(
    http: &Http,
    endpoint: &Endpoint,
    model: &str,
    question: &str,
    texts: &[String],
) -> Result<Vec<f32>> {
    #[derive(serde::Deserialize)]
    struct Reply {
        results: Vec<Item>,
    }
    #[derive(serde::Deserialize)]
    struct Item {
        index: usize,
        relevance_score: f32,
    }
    let body = json!({ "model": model, "query": question, "documents": texts, "top_n": texts.len() });
    let reply: Reply = http.post(endpoint, "/rerank", &body).await?.json().await.map_err(Error::unavailable)?;
    let mut scores = vec![None; texts.len()];
    for item in reply.results {
        if let Some(score) = scores.get_mut(item.index) {
            *score = Some(item.relevance_score).filter(|score| score.is_finite());
        }
    }
    let scores: Option<Vec<f32>> = scores.into_iter().collect();
    scores.ok_or_else(|| Error::Rejected("the reranker did not score every text".into()))
}
