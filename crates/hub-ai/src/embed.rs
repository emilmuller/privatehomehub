use serde_json::{Value, json};

use crate::{Endpoint, Error, OfferedModel, Result, http::Http};

pub async fn embed(http: &Http, endpoint: &Endpoint, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    #[derive(serde::Deserialize)]
    struct Reply {
        data: Vec<Item>,
    }
    #[derive(serde::Deserialize)]
    struct Item {
        index: usize,
        embedding: Vec<f32>,
    }
    let body = json!({ "model": model, "input": texts, "encoding_format": "float" });
    let reply: Reply = http.post(endpoint, "/embeddings", &body).await?.json().await.map_err(Error::unavailable)?;
    let mut items = reply.data;
    items.sort_by_key(|item| item.index);
    if items.len() != texts.len() {
        return Err(Error::Rejected(format!("asked for {} vectors and got {}", texts.len(), items.len())));
    }
    Ok(items.into_iter().map(|item| item.embedding).collect())
}

pub async fn models(http: &Http, endpoint: &Endpoint) -> Result<Vec<OfferedModel>> {
    let list = http.get(endpoint, "/models").await?;
    let models = list["data"].as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(models
        .iter()
        .filter_map(|model| {
            // vLLM, and llama.cpp when it was started with a fixed size.
            let window = [&model["max_model_len"], &model["meta"]["n_ctx"]].into_iter().find_map(Value::as_u64);
            Some(OfferedModel {
                name: model["id"].as_str()?.into(),
                title: None,
                context_window: window.and_then(|window| window.try_into().ok()),
                max_output: None,
            })
        })
        .collect())
}
