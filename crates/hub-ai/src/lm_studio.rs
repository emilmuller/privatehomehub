//! LM Studio loads a model when somebody asks it something, and gives it little to read unless somebody has chosen more.
//! What is longer it cuts or refuses, so the hub loads the model itself, with the size from its settings.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{Endpoint, Model, http::Http, types::USUAL_WINDOW};

/// Only LM Studio has this list.
pub const MODELS: &str = "/api/v1/models";

/// When a model was loaded with how much to read, by its address and name.
pub type Loaded = HashMap<(Option<String>, String, u64), Instant>;

async fn list(http: &Http, own: &Endpoint) -> Vec<Value> {
    match http.get(own, MODELS).await.map(|mut list| list["models"].take()) {
        Ok(Value::Array(models)) => models,
        _ => vec![],
    }
}

fn is(about: &Value, name: &str) -> bool {
    about["key"] == name || instances(about).any(|(id, _)| id == name)
}

/// Those that are loaded, and how much each of them reads.
fn instances(about: &Value) -> impl Iterator<Item = (&str, u64)> {
    let all = about["loaded_instances"].as_array().into_iter().flatten();
    all.filter_map(|one| Some((one["id"].as_str()?, one["config"]["context_length"].as_u64()?)))
}

/// How much each model gets to read. People can choose more.
pub async fn windows(http: &Http, own: &Endpoint) -> impl Fn(&str) -> Option<u32> + use<> {
    let models = list(http, own).await;
    move |name| {
        let most = models.iter().find(|about| is(about, name))?["max_context_length"].as_u64()?;
        most.min(USUAL_WINDOW.into()).try_into().ok()
    }
}

/// Loads a model if it isn't loaded, or has less to read than the hub counts on. If that fails, LM Studio does what it would
/// have done without this.
pub async fn make_room(http: &Http, own: &Endpoint, model: &Model) {
    /// With too little memory it gets less than what was asked for, and asking again would change nothing.
    const AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);
    // Whoever asks meanwhile waits until the model is there.
    let mut loaded = http.loaded.lock().await;
    let models = list(http, own).await;
    let Some(about) = models.iter().find(|about| is(about, &model.name)) else { return };
    let wanted = u64::from(model.context_window).min(about["max_context_length"].as_u64().unwrap_or(u64::MAX));
    let this = (own.base_url.clone(), model.name.clone(), wanted);
    if let Some(reads) = instances(about).map(|(_, reads)| reads).max()
        && (reads >= wanted || loaded.get(&this).is_some_and(|since| since.elapsed() < AGAIN_AFTER))
    {
        return;
    }
    for (id, _) in instances(about) {
        // If this fails, both of them may still fit into the memory.
        let _ = http.post(own, "/api/v1/models/unload", &json!({ "instance_id": id })).await;
    }
    let load = json!({ "model": about["key"], "context_length": wanted });
    let _ = http.post(own, "/api/v1/models/load", &load).await;
    loaded.insert(this, Instant::now());
}
