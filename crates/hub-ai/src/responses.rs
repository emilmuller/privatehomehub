//! OpenAI's Responses API.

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
    let mut events = http.events(&model.endpoint, "/responses", &body(model, request)).await?;
    // The finished message repeats all of them, but not every compatible server fills it in.
    let mut items = Vec::new();
    while let Some(event) = events.next().await {
        let mut event = event?;
        let delta = event["delta"].as_str().unwrap_or_default().to_owned();
        match event["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" | "response.refusal.delta" => on_piece(Piece::Text(delta)),
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                on_piece(Piece::Thinking(delta));
            }
            "response.reasoning_summary_part.added" => on_piece(Piece::Thinking("\n\n".into())),
            "response.output_item.added" if event["item"]["type"] == "function_call" => {
                on_piece(Piece::Call(event["item"]["name"].as_str().unwrap_or_default().into()));
            }
            "response.function_call_arguments.delta" => on_piece(Piece::Input(delta)),
            "response.output_item.done" => items.push(event["item"].take()),
            "response.completed" | "response.incomplete" => return finished(model, &event["response"], items),
            "response.failed" | "error" => {
                let failed = if event["response"].is_object() { &event["response"] } else { &event };
                let overloaded = 0;
                return Err(Error::from_reply(overloaded, http::message_in(&failed.to_string()), None));
            }
            _ => {}
        }
    }
    Err(Error::unavailable("the connection ended in the middle of the answer"))
}

fn finished(model: &Model, response: &Value, items: Vec<Value>) -> Result<Reply> {
    let mut parts = Vec::new();
    let mut refused = false;
    let incomplete = response["incomplete_details"]["reason"].as_str();
    for item in &items {
        match item["type"].as_str().unwrap_or_default() {
            "reasoning" => {
                let text = texts(&item["summary"]);
                let text = if text.is_empty() { texts(&item["content"]) } else { text };
                if !text.is_empty() {
                    parts.push(Part::Thinking { text });
                }
            }
            "message" => {
                refused |= item["content"].as_array().into_iter().flatten().any(|part| part["type"] == "refusal");
                let text = texts(&item["content"]);
                if !text.is_empty() {
                    parts.push(Part::Text { text });
                }
            }
            "function_call" => parts.push(Part::Call(ToolCall {
                id: item["call_id"].as_str().unwrap_or_default().into(),
                name: item["name"].as_str().unwrap_or_default().into(),
                input: parse_input(item["arguments"].as_str().unwrap_or_default(), incomplete.is_some()),
            })),
            "web_search_call" => {
                let query = item["action"]["query"].as_str().unwrap_or("the web");
                parts.push(Part::Provider { title: format!("Searched for {query}") });
            }
            _ => {}
        }
    }
    let stop = match incomplete {
        Some("content_filter") => Stop::Refused,
        Some(_) => Stop::Length,
        None if parts.iter().any(|part| matches!(part, Part::Call(_))) => Stop::Calls,
        None if refused => Stop::Refused,
        None => Stop::Done,
    };
    let usage = &response["usage"];
    Ok(Reply {
        parts,
        stop,
        usage: Usage {
            input: usage["input_tokens"].as_u64().unwrap_or_default(),
            cached: usage["input_tokens_details"]["cached_tokens"].as_u64().unwrap_or_default(),
            output: usage["output_tokens"].as_u64().unwrap_or_default(),
            ..Usage::default()
        },
        original: Some(Original {
            protocol: Protocol::OpenAi,
            model: model.name.clone(),
            content: items,
            container: None,
        }),
    })
}

fn texts(list: &Value) -> String {
    let texts = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str().or_else(|| part["refusal"].as_str()));
    texts.collect::<Vec<_>>().join("\n\n").trim().into()
}

fn body(model: &Model, request: &Request<'_>) -> Value {
    let mut tools: Vec<_> = request
        .known_tools()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.name,
                "description": tool.description,
                "parameters": plain_schema(&tool.input),
                "strict": false,
            })
        })
        .collect();
    let original = model.endpoint.is_original();
    if model.web_search && original {
        tools.push(json!({ "type": "web_search" }));
    }
    let mut body = json!({
        "model": model.name,
        "instructions": request.system,
        "input": request.messages.iter().flat_map(|message| items(model, message)).collect::<Vec<_>>(),
        "tools": tools,
        "stream": true,
        // The hub keeps the conversation itself, OpenAI should not.
        "store": false,
        "max_output_tokens": request.longest(model),
        "reasoning": { "effort": model.effort.name(), "summary": "auto" },
    });
    if original {
        body["include"] = json!(["reasoning.encrypted_content"]);
        body["prompt_cache_key"] = json!(request.conversation);
    }
    body
}

fn picture(Picture { media_type, data }: &Picture) -> Value {
    json!({ "type": "input_image", "detail": "auto", "image_url": format!("data:{media_type};base64,{data}") })
}

fn items(model: &Model, message: &Message) -> Vec<Value> {
    match message {
        Message::User { content } => {
            let content = content.iter().map(|content| match content {
                Content::Text { text } => json!({ "type": "input_text", "text": text }),
                Content::Image { media_type, data } => {
                    picture(&Picture { media_type: media_type.clone(), data: data.clone() })
                }
            });
            vec![json!({ "type": "message", "role": "user", "content": content.collect::<Vec<_>>() })]
        }
        Message::Assistant(reply) => match reply.original_for(model) {
            Some(items) => items.to_vec(),
            None => {
                let mut items = Vec::new();
                let text = reply.text();
                if !text.is_empty() {
                    let content = json!([{ "type": "output_text", "text": text, "annotations": [] }]);
                    items.push(json!({ "type": "message", "role": "assistant", "content": content }));
                }
                items.extend(reply.calls().map(|call| {
                    json!({
                        "type": "function_call",
                        "call_id": call.id,
                        "name": call.name,
                        "arguments": call.input.to_string(),
                    })
                }));
                items
            }
        },
        Message::Tool { call_id, output, pictures, .. } => {
            let output = if pictures.is_empty() {
                json!(output)
            } else {
                let text = json!({ "type": "input_text", "text": output });
                std::iter::once(text).chain(pictures.iter().map(picture)).collect()
            };
            vec![json!({ "type": "function_call_output", "call_id": call_id, "output": output })]
        }
    }
}
