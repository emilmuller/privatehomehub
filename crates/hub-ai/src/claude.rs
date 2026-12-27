//! Anthropic's Messages API, through Anthropic's own library.

use std::time::Duration;

use anthropic::{
    CallError, StreamError,
    types::{beta::messages::MessageCreateParams, models::ModelListParams},
};
use serde_json::{Value, json};

use crate::{
    Cite, Content, Endpoint, Error, Lookup, LookupKind, Message, Model, OfferedModel, Original, Page, Part, Picture,
    Piece, Protocol, Reply, Request, Result, Stop, ToolCall, ToolDefinition, Usage, http,
    lookup::{link, text},
    types::plain_schema,
};

/// From the first word to the last.
const LONGEST_ANSWER: Duration = Duration::from_secs(60 * 60);
/// Under this name, the library gives the input of a call that is no valid JSON.
const NOT_JSON: &str = "INVALID_JSON";

fn client(endpoint: &Endpoint) -> Result<anthropic::Client> {
    let mut client = anthropic::Client::builder()
        .api_key(endpoint.api_key.as_deref().unwrap_or("none"))
        .max_retries(0)
        .connect_timeout(http::LONGEST_KNOCK)
        .read_timeout(http::patience(endpoint))
        .timeout(LONGEST_ANSWER);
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
                price: None,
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
    let mut ear = Ear::default();
    while let Some(event) = stream.try_next().await.map_err(stream_error)? {
        if let Some(piece) = serde_json::to_value(&event).ok().and_then(|event| ear.hear(&event)) {
            on_piece(piece);
        }
    }
    let message = stream.final_message().await.map_err(stream_error)?;
    let message = serde_json::to_value(&message).map_err(Error::unavailable)?;
    Ok(finished(model, message))
}

/// Hears what Claude is doing out of the events of a stream.
#[derive(Default)]
struct Ear {
    lookups: Vec<Lookup>,
    /// The name of the tool of its own that Claude is writing the input for, and the input so far. The tool belongs to
    /// the last one of `lookups`.
    writes: Option<(String, String)>,
}

impl Ear {
    fn hear(&mut self, event: &Value) -> Option<Piece> {
        let (block, delta) = (&event["content_block"], &event["delta"]);
        let text = |key: &str| delta[key].as_str().map(str::to_owned);
        match event["type"].as_str()? {
            "content_block_start" => {
                self.writes = None;
                match block["type"].as_str()? {
                    "tool_use" => Some(Piece::Call(block["name"].as_str()?.into())),
                    "thinking" => Some(Piece::Thinking("\n\n".into())),
                    "server_tool_use" => {
                        let name = block["name"].as_str()?;
                        let lookup = begun(block["id"].as_str()?, name, &block["input"])?;
                        self.writes = Some((name.into(), String::new()));
                        self.lookups.push(lookup.clone());
                        Some(Piece::Web(lookup))
                    }
                    _ => {
                        let lookup = self.lookups.iter_mut().find(|lookup| block["tool_use_id"] == lookup.id)?;
                        lookup.update(over(block)?);
                        Some(Piece::Web(lookup.clone()))
                    }
                }
            }
            "content_block_delta" => match delta["type"].as_str()? {
                "text_delta" => text("text").map(Piece::Text),
                "input_json_delta" => match &mut self.writes {
                    Some((_, input)) => {
                        input.push_str(delta["partial_json"].as_str()?);
                        None
                    }
                    None => text("partial_json").map(Piece::Input),
                },
                "thinking_delta" => text("thinking").map(Piece::Thinking),
                _ => None,
            },
            "content_block_stop" => {
                let (name, input) = self.writes.take()?;
                let lookup = self.lookups.last_mut()?;
                lookup.update(begun(&lookup.id, &name, &serde_json::from_str(&input).ok()?)?);
                Some(Piece::Web(lookup.clone()))
            }
            _ => None,
        }
    }
}

/// What Claude does with one of its own tools. `None` for those that have nothing to do with the web.
fn begun(id: &str, name: &str, input: &Value) -> Option<Lookup> {
    let what = match name {
        "web_search" => LookupKind::Search(input["query"].as_str().map(str::to_owned).into_iter().collect()),
        "web_fetch" => LookupKind::Open(text(&input["url"])),
        "code_execution" => LookupKind::Program(text(&input["code"])),
        "bash_code_execution" => LookupKind::Program(text(&input["command"])),
        _ => return None,
    };
    Some(Lookup { id: id.into(), what, ..Lookup::default() })
}

/// What came out of it. `None` for blocks that are no result of a tool of Claude's own.
fn over(block: &Value) -> Option<Lookup> {
    let id = block["tool_use_id"].as_str()?;
    let content = &block["content"];
    let page = |found: &Value| Page {
        address: text(&found["url"]),
        title: text(&found["title"]),
        age: found["page_age"].as_str().map(str::to_owned),
    };
    let pages = match block["type"].as_str()? {
        "web_search_tool_result" => content.as_array().into_iter().flatten().map(page).collect(),
        "web_fetch_tool_result" if content["url"].is_string() => {
            vec![Page { title: text(&content["content"]["title"]), ..page(content) }]
        }
        kind if kind.ends_with("_tool_result") => Vec::new(),
        _ => return None,
    };
    let problem = content["error_code"].as_str().map(|code| match code {
        "too_many_requests" => "Claude's web search is getting too many requests right now".into(),
        "max_uses_exceeded" => "Claude had no searches left for this request".into(),
        "query_too_long" => "The query was too long".into(),
        "unavailable" => "Claude's web search isn't available right now".into(),
        code => format!("Claude's web search returned an error: {code}"),
    });
    Some(Lookup { id: id.into(), done: true, pages, problem, ..Lookup::default() })
}

fn cites_of(block: &Value) -> impl Iterator<Item = Cite> {
    block["citations"].as_array().into_iter().flatten().filter_map(|cite| {
        let page = Page { address: cite["url"].as_str()?.into(), title: text(&cite["title"]), age: None };
        Some(Cite { page, quote: text(&cite["cited_text"]) })
    })
}

pub(crate) fn cites(content: &[Value]) -> Vec<Cite> {
    content.iter().flat_map(cites_of).collect()
}

/// The text of an answer, with a link behind everything that is from a page. Claude sends such an answer in many small
/// blocks and says for each of them which pages it is from.
pub(crate) fn linked(content: &[Value]) -> String {
    let own: String = content.iter().filter_map(|block| block["text"].as_str()).collect();
    let mut texts: Vec<String> = Vec::new();
    let mut before = "";
    // The pages that the current paragraph has a link to already.
    let mut linked: Vec<String> = Vec::new();
    for block in content {
        let kind = block["type"].as_str().unwrap_or_default();
        let is_first = std::mem::replace(&mut before, kind) != "text";
        if kind != "text" {
            continue;
        }
        let words = block["text"].as_str().unwrap_or_default();
        if is_first {
            texts.push(String::new());
            linked.clear();
        }
        let Some(text) = texts.last_mut() else { continue };
        if words.contains('\n') {
            linked.clear();
        }
        let end = words.trim_end().len();
        text.push_str(&words[..end]);
        let mut links = Vec::new();
        for Cite { page, .. } in cites_of(block) {
            // Claude has written some addresses itself.
            if !linked.contains(&page.address) && !own.contains(&page.address) {
                links.extend(link(&page.address));
                linked.push(page.address);
            }
        }
        if !links.is_empty() {
            text.push_str(&format!(" ({})", links.join(", ")));
        }
        text.push_str(&words[end..]);
    }
    let texts = texts.iter().map(|text| text.trim()).filter(|text| !text.is_empty());
    texts.collect::<Vec<_>>().join("\n\n")
}

fn finished(model: &Model, mut message: Value) -> Reply {
    let mut content = match message["content"].take() {
        Value::Array(content) => content,
        _ => vec![],
    };
    // What was not finished when the answer became too long.
    for block in message["incomplete_content"].as_array_mut().into_iter().flatten() {
        match block["type"].as_str() {
            Some("incomplete_text") => content.push(json!({ "type": "text", "text": block["text"].take() })),
            Some("incomplete_tool_use") => {
                let input = json!({ NOT_JSON: block["partial_json"].take() });
                let (id, name) = (block["tool_use_id"].take(), block["name"].take());
                content.push(json!({ "type": "tool_use", "id": id, "name": name, "input": input }));
            }
            _ => {}
        }
    }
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
                let input = &block["input"];
                let input = if input[NOT_JSON].is_string() { &input[NOT_JSON] } else { input };
                parts.push(Part::Call(ToolCall { id: text("id"), name: text("name"), input: input.clone() }));
            }
            "server_tool_use" => parts.extend(begun(&text("id"), &text("name"), &block["input"]).map(Part::Web)),
            _ => {
                let Some(found) = over(block) else { continue };
                let begun = parts.iter_mut().find_map(|part| match part {
                    Part::Web(lookup) if lookup.id == found.id => Some(lookup),
                    _ => None,
                });
                match begun {
                    Some(lookup) => lookup.update(found),
                    // It began in the answer before this one.
                    None => parts.push(Part::Web(found)),
                }
            }
        }
    }
    let stop = match message["stop_reason"].as_str().unwrap_or_default() {
        "tool_use" => Stop::Calls,
        "max_tokens" | "model_context_window_exceeded" => Stop::Length,
        "pause_turn" => Stop::Pause,
        "refusal" => Stop::Refused,
        _ => Stop::Done,
    };
    let container = message["container"]["id"].as_str().map(str::to_owned);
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
        original: Some(Original { protocol: Protocol::Claude, model: model.name.clone(), content, container }),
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
    /// Tools can be kept back until the result of another one refers to them.
    opens_tools: bool,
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
            opens_tools: original && !old,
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
    let define = |tool: &ToolDefinition| {
        let mut definition = json!({
            "name": tool.name,
            "description": tool.description,
            "input_schema": plain_schema(&tool.input),
        });
        if features.original {
            definition["eager_input_streaming"] = json!(true);
        }
        definition
    };
    let is_later = |tool: &&ToolDefinition| features.opens_tools && tool.on_request;
    let mut tools: Vec<_> = if features.opens_tools {
        request.tools.iter().filter(|tool| !is_later(tool)).map(define).collect()
    } else {
        request.known_tools().map(define).collect()
    };
    if model.web_search && features.adaptive {
        let mut search = json!({ "type": "web_search_20260318", "name": "web_search", "max_uses": 4 });
        if model.name.starts_with("claude-haiku") {
            // Otherwise it writes programs that pick out what matters. For a model this cheap, reading all is faster.
            search["allowed_callers"] = json!(["direct"]);
        }
        tools.push(search);
    }
    if features.original {
        // The tools are most of what is said before every conversation. Remembered by themselves, they also help
        // conversations with other instructions.
        if let Some(last) = tools.last_mut() {
            last["cache_control"] = remember.clone();
        }
        system["cache_control"] = remember.clone();
    }
    // These do not count until they are opened, and what was remembered stays valid when they are.
    tools.extend(request.tools.iter().filter(is_later).map(|tool| {
        let mut definition = define(tool);
        definition["defer_loading"] = json!(true);
        definition
    }));
    let later: Vec<_> = request.tools.iter().filter(is_later).map(|tool| tool.name.as_str()).collect();
    let mut body = json!({
        "model": model.name,
        "max_tokens": request.longest(model),
        "messages": messages(model, request.messages, &later),
    });
    // Claude refuses to remember a text without words.
    if !request.system.is_empty() {
        body["system"] = json!([system]);
    }
    if features.original && request.shared > 0 {
        // Tasks begin many conversations, and most of what is said before each of them is the same.
        let shared = messages(model, &request.messages[..request.shared], &later);
        let place = shared.len().checked_sub(1).zip(shared.last().and_then(|last| last["content"].as_array()));
        if let Some((message, content)) = place {
            body["messages"][message]["content"][content.len() - 1]["cache_control"] = remember.clone();
        }
    }
    if let Some(container) = container(model, request.messages) {
        body["container"] = json!(container);
    }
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

/// Claude wants all results of one round of calls in a single message, followed by what people said meanwhile. `later` are
/// the tools that Claude only knows once a result refers to them.
fn messages(model: &Model, messages: &[Message], later: &[&str]) -> Vec<Value> {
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
                // What Claude found with its own search can only stay while it has that search.
                match reply.original_for(model).filter(|content| model.web_search || !has_searched(content)) {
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
            Message::Tool { call_id, output, is_error, pictures, opens, .. } => {
                let opens: Vec<_> = opens
                    .iter()
                    .filter(|name| later.contains(&name.as_str()))
                    .map(|name| json!({ "type": "tool_reference", "tool_name": name }))
                    .collect();
                let content = if !opens.is_empty() {
                    // Claude reads the whole definitions there, which says more than any text.
                    json!(opens)
                } else if pictures.is_empty() {
                    json!(output)
                } else {
                    let pictures = pictures.iter().map(|Picture { media_type, data }| {
                        let source = json!({ "type": "base64", "media_type": media_type, "data": data });
                        json!({ "type": "image", "source": source })
                    });
                    // Claude refuses the whole conversation when there are pictures in something that has failed.
                    let failed = if *is_error { "[This call failed]\n" } else { "" };
                    let text = json!({ "type": "text", "text": format!("{failed}{output}") });
                    std::iter::once(text).chain(pictures).collect()
                };
                let is_error = *is_error && content.is_string();
                let result =
                    json!({ "type": "tool_result", "tool_use_id": call_id, "content": content, "is_error": is_error });
                add("user", vec![result]);
            }
        }
    }
    give_up_unfinished(&mut result);
    result
}

fn has_searched(content: &[Value]) -> bool {
    content.iter().any(|block| block["type"] == "server_tool_use" || block["tool_use_id"].is_string())
}

/// The calls that Claude's own tools have not answered yet.
pub(crate) fn unfinished(content: &[Value]) -> impl Iterator<Item = &str> {
    let calls = content.iter().filter(|block| block["type"] == "server_tool_use");
    calls.filter_map(|block| block["id"].as_str()).filter(|id| !content.iter().any(|block| block["tool_use_id"] == *id))
}

/// Claude finishes a search of its own only if nothing but the results of our tools comes after it. If somebody said
/// something first, it refuses the whole conversation, now and ever after, so such a search has to go.
fn give_up_unfinished(messages: &mut Vec<Value>) {
    let blocks = |message: &Value| message["content"].as_array().cloned().unwrap_or_default();
    let is_result = |block: &Value| block["type"] == "tool_result";
    let goes_on = match &messages[..] {
        [.., answer, results] if results["role"] == "user" && blocks(results).iter().all(is_result) => {
            Some(answer.clone())
        }
        [.., answer] if answer["role"] == "assistant" => Some(answer.clone()),
        _ => None,
    };
    let goes_on: Vec<_> =
        goes_on.iter().flat_map(blocks).filter_map(|block| block["id"].as_str().map(str::to_owned)).collect();
    // The result can be in a later answer than the call.
    let all: Vec<_> = messages.iter().flat_map(blocks).collect();
    let given_up: Vec<_> = unfinished(&all).filter(|id| !goes_on.iter().any(|other| other == id)).collect();
    if given_up.is_empty() {
        return;
    }
    for message in messages.iter_mut() {
        if let Some(content) = message["content"].as_array_mut() {
            // A program can have called other tools before it was given up.
            let is_part = |block: &Value| {
                let ids = [&block["id"], &block["caller"]["tool_id"]];
                ids.into_iter().any(|id| id.as_str().is_some_and(|id| given_up.contains(&id)))
            };
            content.retain(|block| !is_part(block));
        }
    }
    messages.retain(|message| message["content"].as_array().is_none_or(|content| !content.is_empty()));
}

/// Where an unfinished program goes on.
fn container<'a>(model: &Model, messages: &'a [Message]) -> Option<&'a str> {
    let last = messages.iter().rev().find(|message| !matches!(message, Message::Tool { .. }))?;
    let Message::Assistant(reply) = last else { return None };
    reply.original_for(model).filter(|_| model.web_search)?;
    reply.original.as_ref()?.container.as_deref().filter(|_| reply.waits_for_provider())
}

fn call_error(error: CallError) -> Error {
    match &error {
        CallError::Api(api) => {
            let message = match api.raw_body().trim() {
                "" => api.to_string(),
                body => http::message_in(body),
            };
            Error::from_reply(api.status().as_u16(), message, api.retry_after())
        }
        CallError::Request(_) => Error::Rejected(error.to_string()),
        CallError::Connection(_) => Error::Unreachable(error.to_string()),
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

    fn model() -> Model {
        let endpoint = Endpoint {
            protocol: Protocol::Claude,
            base_url: None,
            api_key: Some("key".into()),
            plan: false,
            passes_on: false,
        };
        Model {
            endpoint,
            name: "claude-opus-5-6".into(),
            context_window: 1_000_000,
            max_output: 8000,
            web_search: true,
            price: None,
            effort: Default::default(),
        }
    }

    #[test]
    fn pictures_never_come_with_an_error() {
        let result = |is_error, with_picture: bool| {
            let picture = Picture { media_type: "image/jpeg".into(), data: "AA==".into() };
            let pictures = with_picture.then_some(picture).into_iter().collect();
            let (call_id, name, output) = ("c".to_owned(), "use_page".to_owned(), "No such key".to_owned());
            let call = Part::Call(ToolCall { id: "c".into(), name: name.clone(), input: json!({}) });
            let answer = Reply { parts: vec![call], stop: Stop::Calls, usage: Usage::default(), original: None };
            let result = Message::Tool { call_id, name, output, is_error, pictures, opens: vec![] };
            messages(&model(), &[Message::Assistant(answer), result], &[])[1]["content"][0].clone()
        };
        let failed = result(true, true);
        assert_eq!((&failed["is_error"], &failed["content"][1]["type"]), (&json!(false), &json!("image")));
        assert_eq!(failed["content"][0]["text"], "[This call failed]\nNo such key");
        assert_eq!((&result(true, false)["is_error"], &result(false, true)["is_error"]), (&json!(true), &json!(false)));
    }

    #[test]
    fn a_call_that_was_cut_off_is_told_from_the_others() {
        let call =
            |id: &str, input: Value| json!({ "type": "tool_use", "id": id, "name": "write_file", "input": input });
        let whole = call("a", json!({ "path": "a" }));
        let half = "{\"path\":\"b\",\"te";
        // Newer versions of the API leave it out of the content.
        let apart =
            json!({ "type": "incomplete_tool_use", "tool_use_id": "b", "name": "write_file", "partial_json": half });
        for message in [
            json!({ "content": [whole, call("b", json!({ NOT_JSON: half }))], "stop_reason": "max_tokens" }),
            json!({ "content": [whole], "incomplete_content": [apart], "stop_reason": "max_tokens" }),
        ] {
            let mut reply = finished(&model(), message);
            assert_eq!(reply.calls().count(), 2);
            assert_eq!(reply.cut_off().map(|call| (&*call.id, call.input.as_str())), Some(("b", Some(half))));
            reply.complete(json!({ "path": "b" }));
            assert_eq!(reply.cut_off(), None);
            assert_eq!(reply.original.unwrap().content[1]["input"], json!({ "path": "b" }));
        }
    }

    #[test]
    fn an_unfinished_search_goes_on_or_is_given_up() {
        let model = model();
        let answer = |content: Vec<Value>| {
            let content = json!({ "content": content, "stop_reason": "tool_use", "container": { "id": "box" } });
            Message::Assistant(finished(&model, content))
        };
        let program = json!({ "type": "server_tool_use", "id": "p", "name": "code_execution", "input": {} });
        let caller = json!({ "type": "code_execution_20260120", "tool_id": "p" });
        let search =
            json!({ "type": "server_tool_use", "id": "s", "name": "web_search", "input": {}, "caller": caller });
        let found = json!({ "type": "web_search_tool_result", "tool_use_id": "s", "content": [], "caller": caller });
        let call = json!({ "type": "tool_use", "id": "c", "name": "delegate", "input": {} });
        let result = Message::Tool {
            call_id: "c".into(),
            name: "delegate".into(),
            output: "Begun".into(),
            is_error: false,
            pictures: vec![],
            opens: vec![],
        };
        let mut said = vec![Message::user("Hi"), answer(vec![program, search, found, call]), result];
        let types = |said: &[Message]| -> Vec<Vec<String>> {
            let types = |message: &Value| {
                let content = message["content"].as_array().unwrap().iter();
                content.map(|block| block["type"].as_str().unwrap().to_owned()).collect()
            };
            messages(&model, said, &[]).iter().map(types).collect()
        };
        assert_eq!(types(&said)[1], ["server_tool_use", "server_tool_use", "web_search_tool_result", "tool_use"]);
        assert_eq!(container(&model, &said), Some("box"));

        // A helper is done, or somebody says something.
        said.push(Message::user("Well?"));
        assert_eq!(types(&said)[1], ["tool_use"]);
        assert_eq!(container(&model, &said), None);

        // The result came in the next answer.
        said.pop();
        said.push(answer(vec![json!({ "type": "code_execution_tool_result", "tool_use_id": "p", "content": {} })]));
        said.push(Message::user("Thanks"));
        assert_eq!(types(&said)[1].len(), 4);
        let without = Model { web_search: false, ..model.clone() };
        assert_eq!(messages(&without, &said, &[])[1]["content"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn asks_for_titles_and_lets_the_tools_be_remembered() {
        let model = model();
        let tool = |name: &str, on_request| ToolDefinition {
            name: name.into(),
            description: "Asks".into(),
            input: json!({ "type": "object" }),
            on_request,
        };
        let tools = [tool("send_mail", true), tool("query", false), tool("browse", true)];
        let call = ToolCall { id: "c".into(), name: "open_tools".into(), input: json!({ "groups": ["mail"] }) };
        let opened =
            Reply { parts: vec![Part::Call(call)], stop: Stop::Calls, usage: Usage::default(), original: None };
        let messages = [
            Message::user("What you know"),
            Message::user("Hello"),
            Message::Assistant(opened),
            Message::Tool {
                call_id: "c".into(),
                name: "open_tools".into(),
                output: "send_mail and one that is gone".into(),
                is_error: false,
                pictures: vec![],
                opens: vec!["send_mail".into(), "gone".into()],
            },
        ];
        let request = Request {
            system: "Help",
            tools: &tools,
            messages: &messages,
            shared: 1,
            job: "test",
            titles: true,
            ..Request::default()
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
        assert_eq!(body(&model, &Request { system: "", ..request }, features).get("system"), None);
        let said = &sent["messages"][0]["content"];
        assert_eq!(said[0]["cache_control"]["type"], "ephemeral");
        assert_eq!((said[1]["text"].as_str(), said[1].get("cache_control")), (Some("Hello"), None));
        // What is only there on request comes last and is not known before a result names it.
        assert_eq!(
            (&sent["tools"][2]["name"], &sent["tools"][2]["defer_loading"]),
            (&json!("send_mail"), &json!(true))
        );
        let result = &sent["messages"][2]["content"][0]["content"];
        assert_eq!(result, &json!([{ "type": "tool_reference", "tool_name": "send_mail" }]));

        // Other servers get to see them when they are open.
        let elsewhere = Endpoint { base_url: Some("http://localhost:11434".into()), ..model.endpoint.clone() };
        let model = Model { endpoint: elsewhere, ..model };
        let sent = body(&model, &request, Features::of(&model));
        let names: Vec<_> =
            sent["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["send_mail", "query"]);
        assert_eq!(sent["messages"][2]["content"][0]["content"], "send_mail and one that is gone");
    }

    fn page(address: &str, title: &str) -> Value {
        json!({ "type": "web_search_result", "url": address, "title": title, "encrypted_content": "x",
            "page_age": "April 30, 2026" })
    }

    #[test]
    fn hears_what_is_searched_for_and_found() {
        let mut ear = Ear::default();
        let mut hear = |event: Value| ear.hear(&event);
        let search = json!({ "type": "server_tool_use", "id": "s", "name": "web_search", "input": {} });
        let write = |bit: &str| {
            json!({ "type": "content_block_delta", "index": 0,
                "delta": { "type": "input_json_delta", "partial_json": bit } })
        };
        let lookup = Lookup { id: "s".into(), ..Lookup::default() };
        assert_eq!(hear(json!({ "type": "content_block_start", "content_block": search })), Some(Piece::Web(lookup)));
        // It is no input of a call of ours.
        assert_eq!(hear(write(r#"{"query": "strol"#)), None);
        assert_eq!(hear(write(r#"ler price"}"#)), None);
        let Some(Piece::Web(lookup)) = hear(json!({ "type": "content_block_stop" })) else { panic!() };
        assert_eq!((lookup.what, lookup.done), (LookupKind::Search(vec!["stroller price".into()]), false));
        let found = json!({ "type": "web_search_tool_result", "tool_use_id": "s", "content": [page("https://a.example", "A")] });
        let found = hear(json!({ "type": "content_block_start", "content_block": found }));
        let Some(Piece::Web(lookup)) = found else { panic!() };
        assert_eq!((lookup.what, lookup.done), (LookupKind::Search(vec!["stroller price".into()]), true));
        assert_eq!(
            (&*lookup.pages[0].address, lookup.pages[0].age.as_deref()),
            ("https://a.example", Some("April 30, 2026"))
        );

        let call = json!({ "type": "tool_use", "id": "c", "name": "query", "input": {} });
        assert_eq!(
            hear(json!({ "type": "content_block_start", "content_block": call })),
            Some(Piece::Call("query".into()))
        );
        assert_eq!(hear(write("{}")), Some(Piece::Input("{}".into())));
    }

    #[test]
    fn links_what_is_from_a_page_and_keeps_what_was_found() {
        let cite = |address: &str| {
            json!([{ "type": "web_search_result_location", "url": address, "title": "A", "encrypted_index": "x",
                "cited_text": "It costs 479 €" }])
        };
        let content = json!([
            { "type": "server_tool_use", "id": "s", "name": "web_search", "input": { "query": "price" } },
            { "type": "web_search_tool_result", "tool_use_id": "s", "content": [page("https://www.a.example/x_(y)", "A")] },
            { "type": "server_tool_use", "id": "t", "name": "web_search", "input": { "query": "more" } },
            { "type": "web_search_tool_result", "tool_use_id": "t",
                "content": { "type": "web_search_tool_result_error", "error_code": "max_uses_exceeded" } },
            { "type": "text", "text": "The first costs " },
            { "type": "text", "text": "479 €", "citations": cite("https://www.a.example/x_(y)") },
            { "type": "text", "text": ", which is less.", "citations": cite("https://www.a.example/x_(y)") },
            { "type": "text", "text": "\n\nThe second: 520 € " , "citations": cite("https://b.example/") },
            { "type": "text", "text": "(https://b.example/)." },
        ]);
        let reply = finished(&model(), json!({ "content": content, "stop_reason": "end_turn" }));
        assert_eq!(
            reply.linked_text(),
            "The first costs 479 € ([a.example](https://www.a.example/x_%28y%29)), which is less.\n\n\
             The second: 520 € (https://b.example/)."
        );
        assert_eq!(reply.text(), "The first costs 479 €, which is less.\n\nThe second: 520 € (https://b.example/).");
        assert_eq!((reply.cites().len(), &*reply.cites()[0].quote), (3, "It costs 479 €"));
        let lookups: Vec<_> = reply
            .parts
            .iter()
            .filter_map(|part| if let Part::Web(lookup) = part { Some(lookup) } else { None })
            .collect();
        assert_eq!(lookups.len(), 2);
        assert_eq!((lookups[0].done, lookups[0].pages.len(), &lookups[0].problem), (true, 1, &None));
        assert!(lookups[1].problem.as_ref().is_some_and(|problem| problem.contains("no searches left")));
    }
}
