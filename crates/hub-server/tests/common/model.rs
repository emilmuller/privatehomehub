//! A pretend AI model.

use std::{sync::Arc, time::Duration};

use axum::{Json, Router, extract::State, response::sse, routing::post};
use futures::StreamExt;
use hub_client::{Session, protocol::ai::*};
use parking_lot::Mutex;
use serde_json::{Value, json};

type Seen = Arc<Mutex<Vec<String>>>;

/// Makes the hub use a model that speaks when somebody asks for something, and says what `script` makes of the last
/// lines. With `call agenda {…}` it uses a tool, and with `a refusal` it declines to answer. Returns every request it got.
pub async fn model(owner: &Session, script: fn(&str) -> &'static str) -> Arc<Mutex<Vec<String>>> {
    let seen = Seen::default();
    let answer = async move |State(seen): State<Seen>, Json(request): Json<Value>| {
        let text = request.to_string();
        // What the hub tells the model on the side can come after the message that needs an answer.
        let mut said = request["messages"].as_array().unwrap().iter().map(|message| message["content"].to_string());
        let last = said.rfind(|text| !text.contains("[For you to know")).unwrap();
        let say = script(&last);
        seen.lock().push(text);
        let piece = json!({ "title": "The bikes", "place": "home", "last": true,
            "code": "function view() { return [list([{ title: 'Red' }])]; }" });
        let call = |id: &str, name: &str, arguments: &str| {
            vec![json!({ "tool_calls": [{ "index": 0, "id": id, "type": "function",
                "function": { "name": name, "arguments": arguments } }] })]
        };
        let deltas = match say.strip_prefix("call ").and_then(|call| call.split_once(' ')) {
            Some((name, arguments)) => call("the-call", name, arguments),
            None if say == "a piece" => call("the-piece", "show", &piece.to_string()),
            None => say.split_inclusive(' ').map(|word| json!({ "content": word })).collect(),
        };
        let mut chunks: Vec<_> = deltas.into_iter().map(|delta| json!({ "choices": [{ "delta": delta }] })).collect();
        let reason = if say == "a refusal" { "content_filter" } else { "stop" };
        chunks.push(json!({ "choices": [{ "delta": {}, "finish_reason": reason }] }));
        let events = futures::stream::iter(chunks).then(async |chunk| {
            tokio::time::sleep(Duration::from_millis(150)).await;
            Ok::<_, std::convert::Infallible>(sse::Event::default().data(chunk.to_string()))
        });
        sse::Sse::new(events)
    };
    let app = Router::new().route("/v1/chat/completions", post(answer)).with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let provider = AiProvider {
        name: "Test".into(),
        protocol: AiProtocol::OpenAiChat,
        address: Some(address),
        key: Some("secret key".into()),
        has_key: true,
        account: None,
        passes_on: false,
    };
    let model = AiModel {
        name: "Fake".into(),
        provider: "Test".into(),
        model: "fake".into(),
        context_window: 100_000,
        max_output: 2000,
        effort: Default::default(),
        web_search: false,
        price: None,
    };
    let settings = AiSettings { providers: vec![provider], models: vec![model], ..AiSettings::default() };
    owner.ai().change_settings(&settings).await.unwrap();
    seen
}
