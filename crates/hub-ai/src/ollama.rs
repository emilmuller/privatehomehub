//! Ollama's own language, for the one thing that it can't be told in the language of OpenAI: how much the model has to
//! read. Without that it goes by the memory of the graphics card. On most computers at home that is 4,096 tokens, and it
//! silently leaves out whatever is more, which is most of what the hub tells a model.
//!
//! Everything else is the same as in [`chat`](crate::chat), so only the words are translated.

use serde_json::{Value, json};

use crate::{Model, types::USUAL_WINDOW};

/// Puts a request for `/chat/completions` into Ollama's words.
pub fn request(mut asks: Value, model: &Model) -> Value {
    let messages: Vec<_> =
        asks["messages"].as_array_mut().into_iter().flatten().map(|one| message(one.take())).collect();
    let longest = if asks["max_tokens"].is_null() { &asks["max_completion_tokens"] } else { &asks["max_tokens"] };
    let mut all = json!({
        "model": asks["model"],
        "messages": messages,
        "stream": true,
        "options": { "num_ctx": model.context_window, "num_predict": longest },
        // Better a refusal than an answer from a model that has not seen everything.
        "truncate": false,
        "shift": false,
    });
    if asks["temperature"].is_number() {
        all["options"]["temperature"] = asks["temperature"].take();
    }
    if asks["tools"].is_array() {
        all["tools"] = asks["tools"].take();
    }
    match asks["reasoning_effort"].as_str() {
        Some("none") => all["think"] = false.into(),
        // Its name for more than a lot.
        Some("xhigh") => all["think"] = "max".into(),
        Some(effort) => all["think"] = effort.into(),
        None => {}
    }
    all
}

fn message(mut from: Value) -> Value {
    let mut to = json!({ "role": from["role"] });
    let content = from["content"].take();
    match content.as_array() {
        Some(parts) => {
            let texts: Vec<_> = parts.iter().filter_map(|part| part["text"].as_str()).collect();
            let picture = |part: &Value| {
                part["image_url"]["url"].as_str()?.split_once("base64,").map(|(_, data)| data.to_owned())
            };
            to["content"] = texts.join("\n").into();
            to["images"] = parts.iter().filter_map(picture).collect();
        }
        None => to["content"] = content,
    }
    if let Some(thoughts) = ["reasoning", "reasoning_content"].into_iter().find(|name| from[*name].is_string()) {
        to["thinking"] = from[thoughts].take();
    }
    if from["tool_call_id"].is_string() {
        to["tool_call_id"] = from["tool_call_id"].take();
        to["tool_name"] = from["name"].take();
    }
    if let Some(calls) = from["tool_calls"].as_array_mut() {
        for (index, call) in calls.iter_mut().enumerate() {
            let input = call["function"]["arguments"].as_str().and_then(|text| serde_json::from_str(text).ok());
            call["function"]["arguments"] = input.unwrap_or_else(|| json!({}));
            call["function"]["index"] = index.into();
        }
        to["tool_calls"] = from["tool_calls"].take();
    }
    to
}

/// Puts a line of its answer into the words of an event from `/chat/completions`.
pub fn event(mut line: Value) -> Value {
    if !line["error"].is_null() {
        return json!({ "error": { "message": line["error"] } });
    }
    let said = &mut line["message"];
    let mut calls = said["tool_calls"].take();
    for call in calls.as_array_mut().into_iter().flatten() {
        call["index"] = call["function"]["index"].take();
        call["function"]["arguments"] = call["function"]["arguments"].to_string().into();
    }
    let delta = json!({ "content": said["content"], "reasoning": said["thinking"], "tool_calls": calls });
    let mut event = json!({ "choices": [{ "delta": delta }] });
    if line["done"] == true {
        event["choices"][0]["finish_reason"] = line["done_reason"].as_str().unwrap_or("stop").into();
        event["usage"] = json!({
            "prompt_tokens": line["prompt_eval_count"],
            "completion_tokens": line["eval_count"],
            "prompt_tokens_details": { "cached_tokens": line["prompt_eval_cached_count"] },
        });
    }
    event
}

/// How much this model gets to read, from what Ollama knows about it. People can choose more.
pub fn window(about: &Value) -> Option<u32> {
    let facts = about["model_info"].as_object()?;
    let most = facts.iter().find(|(name, _)| name.ends_with(".context_length"))?.1.as_u64()?;
    most.min(USUAL_WINDOW.into()).try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Effort, Endpoint, Protocol};

    #[test]
    fn it_says_how_much_the_model_reads() {
        let endpoint = Endpoint {
            protocol: Protocol::OpenAiChat,
            base_url: Some("http://127.0.0.1:11434/v1".into()),
            api_key: None,
            plan: false,
            passes_on: false,
        };
        let model = Model {
            endpoint,
            name: "qwen3".into(),
            context_window: 32_000,
            max_output: 4000,
            effort: Effort::Medium,
            web_search: false,
            price: None,
        };
        let picture = json!({ "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBO" } });
        let tools =
            json!([{ "type": "function", "function": { "name": "search", "description": "", "parameters": {} } }]);
        let asks = json!({
            "model": "qwen3",
            "messages": [
                { "role": "system", "content": "Be kind." },
                { "role": "user", "content": [{ "type": "text", "text": "What is this?" }, picture] },
                {
                    "role": "assistant", "content": "", "reasoning": "I look.",
                    "tool_calls": [{ "id": "a", "type": "function", "function": { "name": "search", "arguments": "{\"text\":\"cat\"}" } }],
                },
                { "role": "tool", "tool_call_id": "a", "name": "search", "content": "A cat" },
            ],
            "stream": true,
            "stream_options": { "include_usage": true },
            "max_tokens": 4000,
            "reasoning_effort": "xhigh",
            "temperature": 0,
            "tools": tools,
        });
        let call = json!({ "id": "a", "type": "function", "function": { "name": "search", "arguments": { "text": "cat" }, "index": 0 } });
        assert_eq!(
            request(asks, &model),
            json!({
                "model": "qwen3",
                "messages": [
                    { "role": "system", "content": "Be kind." },
                    { "role": "user", "content": "What is this?", "images": ["iVBO"] },
                    { "role": "assistant", "content": "", "thinking": "I look.", "tool_calls": [call] },
                    { "role": "tool", "content": "A cat", "tool_call_id": "a", "tool_name": "search" },
                ],
                "stream": true,
                "options": { "num_ctx": 32_000, "num_predict": 4000, "temperature": 0 },
                "truncate": false,
                "shift": false,
                "think": "max",
                "tools": tools,
            })
        );
        let about = json!({ "model_info": { "general.architecture": "qwen3", "qwen3.context_length": 262_144 } });
        assert_eq!(window(&about), Some(32_000));
        assert_eq!(window(&json!({ "model_info": { "gemma.context_length": 8192 } })), Some(8192));
        assert_eq!(window(&json!({})), None);
    }
}
