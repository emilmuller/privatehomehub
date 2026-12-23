//! OpenAI's Chat Completions, mainly for models that run at home.

use std::collections::BTreeMap;

use futures::StreamExt;
use serde_json::{Value, json};

use crate::{
    Content, Error, Message, Model, Part, Piece, Reply, Request, Result, Stop, ToolCall, Usage, http,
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
    let mut finish = None;
    let mut usage = Usage::default();

    while let Some(event) = events.next().await {
        let event = event?;
        if event.get("error").is_some_and(|error| !error.is_null()) {
            return Err(Error::from_reply(0, http::message_in(&event.to_string()), None));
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
            let (id, name, input) = calls.entry(call["index"].as_u64().unwrap_or(position as u64)).or_default();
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
    parts.extend(calls.into_iter().map(|(index, (id, name, input))| {
        let id = if id.is_empty() { format!("call_{index}") } else { id };
        Part::Call(ToolCall { id, name, input: parse_input(&input) })
    }));
    Ok(Reply { parts, stop, usage, original: None })
}

fn body(model: &Model, request: &Request<'_>) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": request.system })];
    messages.extend(request.messages.iter().map(message));
    let limit = request.max_output.unwrap_or(model.max_output);
    let mut body = json!({
        "model": model.name,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        "max_tokens": limit,
    });
    if !request.tools.is_empty() {
        let tools = request.tools.iter().map(|tool| {
            let function =
                json!({ "name": tool.name, "description": tool.description, "parameters": plain_schema(&tool.input) });
            json!({ "type": "function", "function": function })
        });
        body["tools"] = tools.collect();
    }
    body
}

fn message(message: &Message) -> Value {
    match message {
        Message::User { content } => match content.as_slice() {
            // Some servers only accept a list for models that can see.
            [Content::Text { text }] => json!({ "role": "user", "content": text }),
            content => json!({ "role": "user", "content": content.iter().map(|content| match content {
                Content::Text { text } => json!({ "type": "text", "text": text }),
                Content::Image { media_type, data } => {
                    json!({ "type": "image_url", "image_url": { "url": format!("data:{media_type};base64,{data}") } })
                }
            }).collect::<Vec<_>>() }),
        },
        Message::Assistant(reply) => {
            let calls: Vec<_> = reply
                .calls()
                .map(|call| {
                    let function = json!({ "name": call.name, "arguments": call.input.to_string() });
                    json!({ "id": call.id, "type": "function", "function": function })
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
