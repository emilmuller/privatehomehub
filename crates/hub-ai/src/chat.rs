//! OpenAI's Chat Completions, for models that run at home and for the many services that speak the same.

use std::collections::BTreeMap;

use futures::StreamExt;
use serde_json::{Value, json};

use crate::{
    Content, Error, Message, Model, Original, Part, Picture, Piece, Protocol, Reply, Request, Result, Stop, ToolCall,
    Usage, http,
    http::Http,
    types::{parse_input, plain_schema},
};

pub async fn reply(
    http: &Http,
    model: &Model,
    request: &Request<'_>,
    mut on_piece: impl FnMut(Piece),
) -> Result<Reply> {
    let mut events = http.events(&model.endpoint, "/chat/completions", &body(model, request)).await?;
    let mut thinking = String::new();
    let mut text = String::new();
    let mut calls: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
    // What a provider wants back with the call. Gemini signs its calls there.
    let mut extras: BTreeMap<u64, Value> = BTreeMap::new();
    let mut finish = None;
    let mut usage = Usage::default();

    while let Some(event) = events.next().await {
        let event = event?;
        if event.get("error").is_some_and(|error| !error.is_null()) {
            // OpenRouter has the status there that it would have answered with.
            let status = event["error"]["code"].as_u64().and_then(|code| code.try_into().ok()).unwrap_or_default();
            return Err(Error::from_reply(status, http::message_in(&event.to_string()), None));
        }
        if let Some(numbers) = event.get("usage").filter(|usage| usage.is_object()) {
            usage = Usage {
                input: numbers["prompt_tokens"].as_u64().unwrap_or_default(),
                cached: numbers["prompt_tokens_details"]["cached_tokens"].as_u64().unwrap_or_default(),
                output: numbers["completion_tokens"].as_u64().unwrap_or_default(),
                ..Usage::default()
            };
        }
        let choice = &event["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            finish = Some(reason.to_owned());
        }
        let delta = &choice["delta"];
        // Servers do not agree on the name.
        let thought = delta["reasoning_content"].as_str().or_else(|| delta["reasoning"].as_str()).unwrap_or_default();
        if !thought.is_empty() {
            thinking.push_str(thought);
            on_piece(Piece::Thinking(thought.into()));
        }
        if let Some(piece) = delta["content"].as_str().filter(|piece| !piece.is_empty()) {
            text.push_str(piece);
            on_piece(Piece::Text(piece.into()));
        }
        for (position, call) in delta["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let index = call["index"].as_u64().unwrap_or(position as u64);
            if call["extra_content"].is_object() {
                extras.insert(index, call["extra_content"].clone());
            }
            let (id, name, input) = calls.entry(index).or_default();
            id.push_str(call["id"].as_str().filter(|_| id.is_empty()).unwrap_or_default());
            if let Some(piece) = call["function"]["name"].as_str().filter(|_| name.is_empty()) {
                name.push_str(piece);
                on_piece(Piece::Call(piece.into()));
            }
            if let Some(piece) = call["function"]["arguments"].as_str().filter(|piece| !piece.is_empty()) {
                input.push_str(piece);
                on_piece(Piece::Input(piece.into()));
            }
        }
    }

    let stop = match finish.as_deref() {
        None => return Err(Error::unavailable("the connection ended in the middle of the answer")),
        Some("length") => Stop::Length,
        Some("content_filter") => Stop::Refused,
        // Some servers say "stop" although there are calls.
        Some(_) if !calls.is_empty() => Stop::Calls,
        Some(_) => Stop::Done,
    };
    let mut parts = Vec::new();
    if !thinking.trim().is_empty() {
        parts.push(Part::Thinking { text: thinking.trim().into() });
    }
    if !text.trim().is_empty() {
        parts.push(Part::Text { text: text.trim().into() });
    }
    let mut signed = Vec::new();
    parts.extend(calls.into_iter().map(|(index, (id, name, input))| {
        let id = if id.is_empty() { format!("call_{index}") } else { id };
        signed.extend(extras.remove(&index).map(|extra| json!({ "id": id, "extra_content": extra })));
        Part::Call(ToolCall { id, name, input: parse_input(&input, stop == Stop::Length) })
    }));
    let original = (!signed.is_empty()).then(|| Original {
        protocol: Protocol::OpenAiChat,
        model: model.name.clone(),
        content: signed,
        container: None,
    });
    Ok(Reply { parts, stop, usage, original })
}

fn body(model: &Model, request: &Request<'_>) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": request.system })];
    messages.extend(all_messages(model, request.messages));
    let limit = request.longest(model);
    let mut body = json!({
        "model": model.name,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        "max_tokens": limit,
    });
    if !request.tools.is_empty() {
        let tools = request.known_tools().map(|tool| {
            let function =
                json!({ "name": tool.name, "description": tool.description, "parameters": plain_schema(&tool.input) });
            json!({ "type": "function", "function": function })
        });
        body["tools"] = tools.collect();
    }
    match request.max_thinking.filter(|_| model.is_at_home()) {
        None => {}
        // llama.cpp, Ollama and vLLM all know this one.
        Some(0) => body["reasoning_effort"] = "none".into(),
        // The others do without it.
        Some(most) => body["reasoning_budget_tokens"] = most.into(),
    }
    body
}

fn all_messages(model: &Model, messages: &[Message]) -> Vec<Value> {
    let mut all = Vec::new();
    let mut pictures = Vec::new();
    for (at, one) in messages.iter().enumerate() {
        all.push(message(model, one));
        if let Message::Tool { pictures: more, .. } = one {
            pictures.extend(more.iter().map(picture));
        }
        // Results can only be text here, so their pictures follow when all results of the round are there.
        if !pictures.is_empty() && !matches!(messages.get(at + 1), Some(Message::Tool { .. })) {
            let text = json!({ "type": "text", "text": "[The pictures from the results above, in the same order]" });
            let content: Vec<_> = std::iter::once(text).chain(pictures.drain(..)).collect();
            all.push(json!({ "role": "user", "content": content }));
        }
    }
    all
}

fn picture(Picture { media_type, data }: &Picture) -> Value {
    json!({ "type": "image_url", "image_url": { "url": format!("data:{media_type};base64,{data}") } })
}

fn message(model: &Model, message: &Message) -> Value {
    match message {
        Message::User { content } => match content.as_slice() {
            // Some servers only accept a list for models that can see.
            [Content::Text { text }] => json!({ "role": "user", "content": text }),
            content => json!({ "role": "user", "content": content.iter().map(|content| match content {
                Content::Text { text } => json!({ "type": "text", "text": text }),
                Content::Image { media_type, data } => {
                    picture(&Picture { media_type: media_type.clone(), data: data.clone() })
                }
            }).collect::<Vec<_>>() }),
        },
        Message::Assistant(reply) => {
            let calls: Vec<_> = reply
                .calls()
                .map(|call| {
                    let function = json!({ "name": call.name, "arguments": call.input.to_string() });
                    let mut written = json!({ "id": call.id, "type": "function", "function": function });
                    let signed = reply.original_for(model).and_then(|all| all.iter().find(|one| one["id"] == *call.id));
                    if let Some(signed) = signed {
                        written["extra_content"] = signed["extra_content"].clone();
                    }
                    written
                })
                .collect();
            let mut message = json!({ "role": "assistant", "content": reply.text() });
            if !calls.is_empty() {
                message["tool_calls"] = calls.into();
            }
            message
        }
        Message::Tool { call_id, name, output, .. } => {
            json!({ "role": "tool", "tool_call_id": call_id, "name": name, "content": output })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Effort, Endpoint};

    #[test]
    fn a_signature_goes_back_to_the_model_that_gave_it() {
        let model = |name: &str| Model {
            endpoint: Endpoint {
                protocol: Protocol::OpenAiChat,
                base_url: None,
                api_key: None,
                plan: false,
                passes_on: false,
            },
            name: name.into(),
            context_window: 100_000,
            max_output: 8000,
            effort: Effort::Low,
            web_search: false,
            price: None,
        };
        let signed = json!({ "google": { "thought_signature": "abc" } });
        let reply = Message::Assistant(Reply {
            parts: vec![Part::Call(ToolCall { id: "1".into(), name: "look".into(), input: json!({}) })],
            stop: Stop::Calls,
            usage: Usage::default(),
            original: Some(Original {
                protocol: Protocol::OpenAiChat,
                model: "gemini".into(),
                content: vec![json!({ "id": "1", "extra_content": signed })],
                container: None,
            }),
        });
        assert_eq!(message(&model("gemini"), &reply)["tool_calls"][0]["extra_content"], signed);
        assert_eq!(message(&model("other"), &reply)["tool_calls"][0].get("extra_content"), None);
    }

    #[test]
    fn only_models_at_home_are_told_how_long_to_think() {
        let sent = |address: &str, max_thinking| {
            let base_url = Some(address.to_owned());
            let model = Model {
                endpoint: Endpoint {
                    protocol: Protocol::OpenAiChat,
                    base_url,
                    api_key: None,
                    plan: false,
                    passes_on: false,
                },
                name: "qwen".into(),
                context_window: 100_000,
                max_output: 8000,
                effort: Effort::Low,
                web_search: false,
                price: None,
            };
            let body = body(&model, &Request { max_thinking, ..Request::default() });
            [body["reasoning_effort"].clone(), body["reasoning_budget_tokens"].clone()]
        };
        let (home, outside) = ("http://127.0.0.1:8080/v1", "https://models.example/v1");
        assert_eq!(sent(home, Some(0)), [json!("none"), json!(null)]);
        assert_eq!(sent(home, Some(3000)), [json!(null), json!(3000)]);
        assert_eq!(sent(home, None), [json!(null), json!(null)]);
        assert_eq!(sent(outside, Some(0)), [json!(null), json!(null)]);
    }
}
