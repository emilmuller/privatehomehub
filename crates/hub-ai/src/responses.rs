//! OpenAI's Responses API.

use futures::StreamExt;
use serde_json::{Value, json};

use crate::{
    Cite, Content, Error, Lookup, LookupKind, Message, Model, Original, Page, Part, Picture, Piece, Protocol, Reply,
    Request, Result, Stop, ToolCall, Usage, http,
    http::Http,
    lookup::text,
    types::{parse_input, plain_schema},
    wants::{Wants, begin},
};

pub async fn reply(
    http: &Http,
    model: &Model,
    request: &Request<'_>,
    mut on_piece: impl FnMut(Piece),
) -> Result<Reply> {
    let mut events = begin(http, model, "/responses", &|wants| body(model, request, wants)).await?;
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
            "response.output_item.added" if event["item"]["type"] == "web_search_call" => {
                on_piece(Piece::Web(lookup(&event["item"])));
            }
            "response.output_item.done" => {
                let item = event["item"].take();
                if item["type"] == "web_search_call" {
                    on_piece(Piece::Web(lookup(&item)));
                }
                items.push(item);
            }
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
            "web_search_call" => parts.push(Part::Web(lookup(item))),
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
            // Opening the pages that it found costs nothing extra.
            searches: items.iter().filter(|item| item["action"]["type"] == "search").count() as u64,
        },
        original: Some(Original {
            protocol: Protocol::OpenAi,
            model: model.name.clone(),
            content: items,
            container: None,
        }),
    })
}

/// What OpenAI does on the web, from the item that stands for it.
fn lookup(item: &Value) -> Lookup {
    let action = &item["action"];
    let what = match action["type"].as_str() {
        Some("open_page") => LookupKind::Open(text(&action["url"])),
        Some("find_in_page") => LookupKind::Find { address: text(&action["url"]), text: text(&action["pattern"]) },
        _ => {
            let several = action["queries"].as_array().filter(|queries| !queries.is_empty());
            let queries = several.map_or(std::slice::from_ref(&action["query"]), Vec::as_slice);
            LookupKind::Search(queries.iter().filter_map(|query| query.as_str().map(str::to_owned)).collect())
        }
    };
    let sources = action["sources"].as_array().into_iter().flatten();
    let pages = sources.filter_map(|source| Some(Page { address: source["url"].as_str()?.into(), ..Page::default() }));
    let status = item["status"].as_str();
    Lookup {
        id: text(&item["id"]),
        what,
        done: matches!(status, Some("completed" | "failed" | "incomplete")),
        pages: pages.collect(),
        problem: (status == Some("failed")).then(|| "OpenAI's web search didn't work this time".into()),
    }
}

pub(crate) fn cites(items: &[Value]) -> Vec<Cite> {
    let contents = items.iter().flat_map(|item| item["content"].as_array().into_iter().flatten());
    let notes = contents.flat_map(|content| content["annotations"].as_array().into_iter().flatten());
    notes
        .filter(|note| note["type"] == "url_citation")
        .map(|note| {
            let page = Page { address: text(&note["url"]), title: text(&note["title"]), age: None };
            Cite { page, quote: String::new() }
        })
        .collect()
}

fn texts(list: &Value) -> String {
    let texts = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str().or_else(|| part["refusal"].as_str()));
    texts.collect::<Vec<_>>().join("\n\n").trim().into()
}

fn body(model: &Model, request: &Request<'_>, wants: Wants) -> Value {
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
    });
    if let Some(effort) = wants.effort(model) {
        body["reasoning"] = json!({ "effort": effort, "summary": "auto" });
    }
    if !model.endpoint.plan {
        // https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations
        body["max_output_tokens"] = json!(request.longest(model));
    }
    if original {
        // The second one is every page that a search looked at, and not only those that the answer names.
        body["include"] = json!(["reasoning.encrypted_content", "web_search_call.action.sources"]);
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
                        "arguments": call.written_input().to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_was_looked_up() {
        let begun = lookup(&json!({ "type": "web_search_call", "id": "w", "status": "in_progress" }));
        assert_eq!(begun, Lookup { id: "w".into(), ..Lookup::default() });
        let action = json!({ "type": "search", "query": "a", "queries": ["a", "b"],
            "sources": [{ "type": "url", "url": "https://a.example" }] });
        let search = lookup(&json!({ "id": "w", "status": "completed", "action": action }));
        assert_eq!(search.what, LookupKind::Search(vec!["a".into(), "b".into()]));
        assert_eq!((search.done, &*search.pages[0].address), (true, "https://a.example"));
        let action = json!({ "type": "find_in_page", "url": "https://a.example", "pattern": "price" });
        let find = lookup(&json!({ "id": "f", "status": "completed", "action": action }));
        assert_eq!(find.what, LookupKind::Find { address: "https://a.example".into(), text: "price".into() });
    }
}
