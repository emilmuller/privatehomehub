//! Anthropic's Messages API, through Anthropic's own library.

use std::time::Duration;

use anthropic::{
    CallError, StreamError,
    types::{
        beta::messages::{BetaMessageStreamEvent, MessageCreateParams},
        models::ModelListParams,
    },
};
use serde_json::{Value, json};

use crate::{
    Content, Endpoint, Error, Message, Model, OfferedModel, Original, Part, Piece, Protocol, Reply, Request, Result,
    Stop, ToolCall, Usage, types::plain_schema,
};

fn client(endpoint: &Endpoint) -> Result<anthropic::Client> {
    let mut client = anthropic::Client::builder()
        .api_key(endpoint.api_key.as_deref().unwrap_or("none"))
        .max_retries(0)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(15 * 60))
        .timeout(Duration::from_secs(15 * 60));
    if let Some(url) = &endpoint.base_url {
        // The library adds the version itself, people often paste it.
        client = client.base_url(url.trim_end_matches('/').trim_end_matches("/v1"));
    }
    client.build().map_err(|error| Error::Rejected(error.to_string()))
}

pub async fn models(endpoint: &Endpoint) -> Result<Vec<OfferedModel>> {
    let page = client(endpoint)?.models().list(ModelListParams::new()).await.map_err(call_error)?;
    let page = serde_json::to_value(&page.data).map_err(Error::unavailable)?;
    let number = |value: &Value| value.as_u64().and_then(|number| number.try_into().ok());
    Ok(page
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            Some(OfferedModel {
                name: model["id"].as_str()?.into(),
                title: model["display_name"].as_str().map(Into::into),
                context_window: number(&model["max_input_tokens"]),
                max_output: number(&model["max_tokens"]),
            })
        })
        .collect())
}

pub async fn reply(model: &Model, request: &Request<'_>, mut on_piece: impl FnMut(Piece)) -> Result<Reply> {
    let mut features = Features::of(model);
    features.titles = features.adaptive && request.titles;
    let mut params: MessageCreateParams =
        serde_json::from_value(body(model, request, features)).map_err(|error| Error::Rejected(error.to_string()))?;
    for beta in features.betas() {
        params = params.add_beta(beta);
    }
    let client = client(&model.endpoint)?;
    let mut stream = client.beta().messages().create_stream(params).accumulate().await.map_err(call_error)?;
    while let Some(event) = stream.try_next().await.map_err(stream_error)? {
        if let Some(piece) = piece(&event) {
            on_piece(piece);
        }
    }
    let message = stream.final_message().await.map_err(stream_error)?;
    let message = serde_json::to_value(&message).map_err(Error::unavailable)?;
    Ok(finished(model, message))
}

fn piece(event: &BetaMessageStreamEvent) -> Option<Piece> {
    let event = serde_json::to_value(event).ok()?;
    let delta = &event["delta"];
    let text = |key: &str| delta[key].as_str().map(str::to_owned);
    match event["type"].as_str()? {
        "content_block_start" if event["content_block"]["type"] == "tool_use" => {
            Some(Piece::Call(event["content_block"]["name"].as_str()?.into()))
        }
        "content_block_start" if event["content_block"]["type"] == "thinking" => Some(Piece::Thinking("\n\n".into())),
        "content_block_delta" => match delta["type"].as_str()? {
            "text_delta" => text("text").map(Piece::Text),
            "input_json_delta" => text("partial_json").map(Piece::Input),
            "thinking_delta" => text("thinking").map(Piece::Thinking),
            _ => None,
        },
        _ => None,
    }
}

fn finished(model: &Model, mut message: Value) -> Reply {
    let mut content = match message["content"].take() {
        Value::Array(content) => content,
        _ => vec![],
    };
    // When another Claude took over after a refusal, what the first one thought and wanted to do no longer counts.
    if let Some(takeover) = content.iter().rposition(|block| block["type"] == "fallback") {
        let mut position = 0;
        content.retain(|block| {
            position += 1;
            position > takeover
                || !matches!(block["type"].as_str(), Some("thinking" | "redacted_thinking" | "tool_use"))
        });
    }
    content.retain(|block| !(block["type"] == "text" && block["text"].as_str().is_some_and(str::is_empty)));

    let mut parts: Vec<Part> = Vec::new();
    for block in &content {
        let text = |key: &str| block[key].as_str().unwrap_or_default().trim().to_owned();
        match block["type"].as_str().unwrap_or_default() {
            "thinking" if !text("thinking").is_empty() => parts.push(Part::Thinking { text: text("thinking") }),
            "text" => match parts.last_mut() {
                // Answers with sources arrive in many small blocks that belong together.
                Some(Part::Text { text }) => text.push_str(block["text"].as_str().unwrap_or_default()),
                _ => parts.push(Part::Text { text: block["text"].as_str().unwrap_or_default().trim_start().into() }),
            },
            "tool_use" => {
                parts.push(Part::Call(ToolCall { id: text("id"), name: text("name"), input: block["input"].clone() }));
            }
            "server_tool_use" if block["name"] == "web_search" => {
                let query = block["input"]["query"].as_str().unwrap_or("the web");
                parts.push(Part::Provider { title: format!("Searched for {query}") });
            }
            _ => {}
        }
    }
    let stop = match message["stop_reason"].as_str().unwrap_or_default() {
        "tool_use" => Stop::Calls,
        "max_tokens" | "model_context_window_exceeded" => Stop::Length,
        "pause_turn" => Stop::Pause,
        "refusal" => Stop::Refused,
        _ => Stop::Done,
    };
    let number = |key: &str| message["usage"][key].as_u64().unwrap_or_default();
    let cached = number("cache_read_input_tokens");
    Reply {
        parts,
        stop,
        usage: Usage {
            input: number("input_tokens") + cached + number("cache_creation_input_tokens"),
            cached,
            output: number("output_tokens"),
            searches: message["usage"]["server_tool_use"]["web_search_requests"].as_u64().unwrap_or_default(),
        },
        original: Some(Original { protocol: Protocol::Claude, model: model.name.clone(), content }),
    }
}

/// What this model at this address understands beyond the basics.
#[derive(Clone, Copy)]
struct Features {
    original: bool,
    /// Chooses by itself how long to think.
    adaptive: bool,
    /// Reasoning is only valid in the conversation it was made in.
    bound_thinking: bool,
    /// Says in a few words what it thinks about while it does.
    titles: bool,
    /// Another Claude may take over when this one refuses by mistake.
    fallback: bool,
}

impl Features {
    fn of(model: &Model) -> Self {
        let original = model.endpoint.is_original();
        let is =
            |names: &[&str]| original && names.iter().any(|name| model.name.starts_with(&format!("claude-{name}")));
        // Everything before 4.6 needs to be told how long to think. New names are assumed to work like today's.
        let old = is(&[
            "3",
            "opus-4-0",
            "opus-4-1",
            "opus-4-2",
            "opus-4-5",
            "sonnet-4-2",
            "sonnet-4-5",
            "haiku-4",
            "haiku-3",
        ]);
        let before_binding = old
            || is(&["opus-4", "sonnet-4", "opus-5-0", "sonnet-5-0"])
            || ["claude-opus-5", "claude-sonnet-5", "claude-fable-5"].contains(&model.name.as_str());
        Self {
            original,
            adaptive: original && !old,
            bound_thinking: original && !before_binding,
            titles: false,
            fallback: is(&["fable-5-1", "fable-5-2", "opus-5", "sonnet-5-5", "sonnet-5-6"]),
        }
    }

    fn betas(self) -> impl Iterator<Item = &'static str> {
        let bound = self.bound_thinking.then_some("thinking-binding-controls-2026-08-01");
        let fallback = self.fallback.then_some("server-side-fallback-2026-07-01");
        let titles = self.titles.then_some("thinking-display-titles-2026-12-01");
        bound.into_iter().chain(fallback).chain(titles)
    }
}

fn body(model: &Model, request: &Request<'_>, features: Features) -> Value {
    let remember = json!({ "type": "ephemeral" });
    let mut system = json!({ "type": "text", "text": request.system });
    let mut tools: Vec<_> = request
        .tools
        .iter()
        .map(|tool| {
            let mut definition = json!({
                "name": tool.name,
                "description": tool.description,
                "input_schema": plain_schema(&tool.input),
            });
            if features.original {
                definition["eager_input_streaming"] = json!(true);
            }
            definition
        })
        .collect();
    if model.web_search && features.adaptive {
        tools.push(json!({ "type": "web_search_20260318", "name": "web_search", "max_uses": 8 }));
    }
    if features.original {
        // The tools are most of what is said before every conversation. Remembered by themselves, they also help
        // conversations with other instructions.
        if let Some(last) = tools.last_mut() {
            last["cache_control"] = remember.clone();
        }
        system["cache_control"] = remember.clone();
    }
    let mut body = json!({
        "model": model.name,
        "max_tokens": request.max_output.unwrap_or(model.max_output),
        "system": [system],
        "messages": messages(model, request.messages),
    });
    if !tools.is_empty() {
        body["tools"] = tools.into();
    }
    if features.original {
        body["cache_control"] = remember;
    }
    if features.adaptive {
        body["thinking"] =
            json!({ "type": "adaptive", "display": if features.titles { "titles" } else { "summarized" } });
        body["output_config"] = json!({ "effort": model.effort.name() });
    }
    if features.bound_thinking {
        // After compaction the start of the conversation is different. Then Claude should do without its earlier
        // reasoning instead of refusing the whole conversation.
        body["thinking"]["block_binding"] = json!({ "prefix_mismatch_behavior": "drop_block" });
    }
    if features.fallback {
        body["fallbacks"] = json!("default");
    }
    body
}

/// Claude wants all results of one round of calls in a single message, followed by what people said meanwhile.
fn messages(model: &Model, messages: &[Message]) -> Vec<Value> {
    let mut result: Vec<Value> = Vec::new();
    let mut add = |role: &str, content: Vec<Value>| {
        if content.is_empty() {
            return;
        }
        match result.last_mut().filter(|last| last["role"] == role).and_then(|last| last["content"].as_array_mut()) {
            Some(last) => last.extend(content),
            None => result.push(json!({ "role": role, "content": content })),
        }
    };
    for message in messages {
        match message {
            Message::User { content } => add(
                "user",
                content
                    .iter()
                    .map(|content| match content {
                        Content::Text { text } => json!({ "type": "text", "text": text }),
                        Content::Image { media_type, data } => {
                            let source = json!({ "type": "base64", "media_type": media_type, "data": data });
                            json!({ "type": "image", "source": source })
                        }
                    })
                    .collect(),
            ),
            Message::Assistant(reply) => add(
                "assistant",
                match reply.original_for(model) {
                    Some(content) => content.to_vec(),
                    None => reply
                        .parts
                        .iter()
                        .filter_map(|part| match part {
                            Part::Text { text } if !text.trim().is_empty() => {
                                Some(json!({ "type": "text", "text": text }))
                            }
                            Part::Call(call) => {
                                // Claude insists on an object, other models may have written something else.
                                let input = if call.input.is_object() {
                                    call.input.clone()
                                } else {
                                    json!({ "input": call.input })
                                };
                                Some(json!({ "type": "tool_use", "id": call.id, "name": call.name, "input": input }))
                            }
                            _ => None,
                        })
                        .collect(),
                },
            ),
            Message::Tool { call_id, output, is_error, .. } => add(
                "user",
                vec![json!({ "type": "tool_result", "tool_use_id": call_id, "content": output, "is_error": is_error })],
            ),
        }
    }
    result
}

fn call_error(error: CallError) -> Error {
    match &error {
        CallError::Api(api) => {
            let message = api.message().map_or_else(|| api.to_string(), str::to_owned);
            Error::from_reply(api.status().as_u16(), message, api.retry_after())
        }
        CallError::Request(_) => Error::Rejected(error.to_string()),
        _ => Error::unavailable(error),
    }
}

fn stream_error(error: StreamError) -> Error {
    match &error {
        StreamError::Event(event) => {
            let message = event.message().map_or_else(|| event.to_string(), str::to_owned);
            Error::from_reply(0, message, event.retry_after())
        }
        _ => Error::unavailable(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Endpoint, ToolDefinition};

    #[test]
    fn asks_for_titles_and_lets_the_tools_be_remembered() {
        let endpoint = Endpoint { protocol: Protocol::Claude, base_url: None, api_key: Some("key".into()) };
        let model = Model {
            endpoint,
            name: "claude-opus-5-6".into(),
            context_window: 1_000_000,
            max_output: 8000,
            web_search: true,
            effort: Default::default(),
        };
        let tools =
            [ToolDefinition { name: "query".into(), description: "Asks".into(), input: json!({ "type": "object" }) }];
        let messages = [Message::user("Hello")];
        let request = Request {
            system: "Help",
            tools: &tools,
            messages: &messages,
            conversation: None,
            titles: true,
            max_output: None,
        };
        let mut features = Features::of(&model);
        features.titles = true;
        assert!(features.betas().any(|beta| beta.contains("titles")));
        let params: MessageCreateParams = serde_json::from_value(body(&model, &request, features)).unwrap();
        let sent = serde_json::to_value(&params).unwrap();
        assert_eq!(sent["thinking"]["display"], "titles");
        assert_eq!(sent["tools"][0].get("cache_control"), None);
        assert_eq!(sent["tools"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(sent["system"][0]["cache_control"]["type"], "ephemeral");
    }
}
