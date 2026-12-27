use serde_json::{Value, json};

use crate::{
    Endpoint, Error, OfferedModel, Price, Result,
    http::{Http, Program},
    lm_studio, ollama,
};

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
    if let Some(models) = list["models"].as_array().filter(|_| endpoint.plan) {
        return Ok(models.iter().filter_map(of_a_plan).collect());
    }
    let models = list["data"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut offered: Vec<_> = models
        .iter()
        .filter_map(|model| {
            let number = |places: &[&Value]| {
                places.iter().find_map(|place| place.as_u64()).and_then(|number| number.try_into().ok())
            };
            let name = model["id"].as_str()?;
            Some(OfferedModel {
                name: name.into(),
                title: model["name"].as_str().filter(|title| *title != name && !title.is_empty()).map(Into::into),
                // vLLM, llama.cpp when it was started with a fixed size, OpenRouter and Mistral.
                context_window: number(&[
                    &model["max_model_len"],
                    &model["meta"]["n_ctx"],
                    &model["context_length"],
                    &model["max_context_length"],
                ]),
                max_output: number(&[&model["top_provider"]["max_completion_tokens"]]),
                price: price(&model["pricing"]),
            })
        })
        .collect();
    // Without an answer, people say how much it is.
    match http.program(endpoint).await {
        Some((Program::Ollama, own)) => {
            let ask = offered.iter_mut().map(async |model| {
                let about = http.post(&own, "/api/show", &json!({ "model": model.name })).await?;
                model.context_window = ollama::window(&about.json().await.map_err(Error::unavailable)?);
                Ok::<_, Error>(())
            });
            futures::future::join_all(ask).await;
        }
        Some((Program::LmStudio, own)) => {
            let window = lm_studio::windows(http, &own).await;
            offered.iter_mut().for_each(|model| model.context_window = window(&model.name));
        }
        _ => {}
    }
    Ok(offered)
}

/// ChatGPT has a list of its own for each plan, best first, and says which ones are for people to choose.
fn of_a_plan(model: &Value) -> Option<OfferedModel> {
    let number = |name: &str| model[name].as_u64().and_then(|number| number.try_into().ok());
    (model["visibility"].as_str().unwrap_or("list") == "list").then_some(OfferedModel {
        name: model["slug"].as_str()?.into(),
        title: model["display_name"].as_str().filter(|title| !title.is_empty()).map(Into::into),
        context_window: number("context_window"),
        max_output: number("max_output_tokens"),
        price: None,
    })
}

/// OpenRouter says in dollars for one token what a model costs, as text.
fn price(pricing: &Value) -> Option<Price> {
    let dollars = |name: &str| {
        let price: f64 = pricing[name].as_str()?.parse().ok()?;
        (price >= 0.).then_some(price * 1e6)
    };
    let (input, output) = (dollars("prompt")?, dollars("completion")?);
    Some(Price { input, cached: dollars("input_cache_read").unwrap_or(input), output })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_are_for_a_million_tokens() {
        let known =
            price(&json!({ "prompt": "0.0000004", "completion": "0.0000016", "input_cache_read": "0.0000001" }));
        let known =
            known.map(|price| [price.input, price.cached, price.output].map(|dollars| (dollars * 100.).round()));
        assert_eq!(known, Some([40., 10., 160.]));
        // What is free there still has an account behind it, and what depends on the request has no price.
        assert_eq!(price(&json!({ "prompt": "0", "completion": "0" })).map(|price| price.output), Some(0.));
        assert_eq!(price(&json!({ "prompt": "-1", "completion": "-1" })), None);
        assert_eq!(price(&Value::Null), None);
    }
}
