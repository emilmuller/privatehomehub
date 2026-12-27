//! OpenAI's Chat Completions, for models that run at home and for the many services that speak the same.

use futures::{Stream, StreamExt};
use serde_json::{Map, Value, json};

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
    let mut answer = Answer::default();
    let mut events = begin(http, model, request).await?;
    while let Some(event) = events.next().await {
        answer.hear(&event?, &mut on_piece)?;
    }
    answer.end(model)
}

/// Sends the request, in another form if the service refuses the usual one.
async fn begin(
    http: &Http,
    model: &Model,
    request: &Request<'_>,
) -> Result<impl Stream<Item = Result<Value>> + Unpin + Send + use<>> {
    let known = http.wants(model);
    let (mut wants, mut first) = (known, None);
    loop {
        match http.events(&model.endpoint, "/chat/completions", &body(model, request, wants)).await {
            Ok(events) => {
                if wants != known {
                    http.wants_from_now_on(model, wants);
                }
                return Ok(events);
            }
            Err(error) => match wants.after(&error) {
                Some(more) => {
                    wants = more;
                    first.get_or_insert(error);
                }
                None => return Err(first.unwrap_or(error)),
            },
        }
    }
}

/// What a service wants although most others do without it. Nobody says so beforehand, so it is found out when it refuses a
/// request, and known from then on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wants {
    /// The person and the model take turns, the ids of calls are short, and there is nothing that is not in the standard.
    /// That is how Mistral and the templates of many models at home want it.
    order: bool,
    /// Something to read as the thoughts behind every answer, also where another model gave it. DeepSeek and Kimi want that.
    thoughts: bool,
}

impl Wants {
    /// What to try after this error, if anything.
    fn after(self, error: &Error) -> Option<Self> {
        let said = error.said().to_lowercase();
        let is_about = |words: &[&str]| words.iter().any(|word| said.contains(word));
        match error {
            Error::Rejected(_) => {}
            // llama.cpp calls it a mistake of its own when a template refuses something.
            Error::Unavailable { .. } if is_about(&["role", "template", "jinja"]) => {}
            _ => return None,
        }
        match () {
            () if !self.thoughts && is_about(&["reasoning"]) => Some(Self { thoughts: true, ..self }),
            () if !self.order => Some(Self { order: true, ..self }),
            () => None,
        }
    }
}

/// What has come of an answer so far.
#[derive(Default)]
struct Answer {
    thinking: String,
    /// The name under which the thoughts came, and the parts that some providers have signed. Both go back as they were.
    thoughts_as: Option<&'static str>,
    details: Vec<Value>,
    text: String,
    marked: Marked,
    calls: Vec<Written>,
    finish: Option<String>,
    usage: Usage,
}

/// A call that comes in pieces.
#[derive(Default)]
struct Written {
    /// Which of them it is, as the server counts.
    index: u64,
    id: String,
    name: String,
    input: String,
    /// What a provider wants back with the call. Gemini signs its calls there.
    extra: Option<Value>,
}

impl Written {
    fn is_whole(&self) -> bool {
        serde_json::from_str::<Map<String, Value>>(&self.input).is_ok()
    }
}

impl Answer {
    fn hear(&mut self, event: &Value, on_piece: &mut impl FnMut(Piece)) -> Result<()> {
        if event.get("error").is_some_and(|error| !error.is_null()) {
            // OpenRouter has the status there that it would have answered with.
            let status = event["error"]["code"].as_u64().and_then(|code| code.try_into().ok()).unwrap_or_default();
            return Err(Error::from_reply(status, http::message_in(&event.to_string()), None));
        }
        if let Some(numbers) = event.get("usage").filter(|usage| usage.is_object()) {
            self.usage = Usage {
                input: numbers["prompt_tokens"].as_u64().unwrap_or_default(),
                cached: numbers["prompt_tokens_details"]["cached_tokens"].as_u64().unwrap_or_default(),
                output: numbers["completion_tokens"].as_u64().unwrap_or_default(),
                ..Usage::default()
            };
        }
        let choice = &event["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish = Some(reason.to_owned());
        }
        let delta = &choice["delta"];
        // Servers do not agree on the name.
        let thought =
            ["reasoning_content", "reasoning"].into_iter().find_map(|name| Some((name, delta[name].as_str()?)));
        if let Some((name, thought)) = thought {
            self.thoughts_as = Some(name);
            self.add(thought.into(), String::new(), on_piece);
        }
        for detail in delta["reasoning_details"].as_array().into_iter().flatten() {
            self.add_detail(detail);
        }
        // Mistral sends a list as long as thoughts are in there.
        let chunks = delta["content"].as_array().into_iter().flatten();
        for (thoughts, text) in chunks.map(|chunk| (&chunk["thinking"], chunk["text"].as_str().unwrap_or_default())) {
            let thought: String =
                thoughts.as_array().into_iter().flatten().filter_map(|thought| thought["text"].as_str()).collect();
            if thoughts.is_array() {
                self.thoughts_as = Some("content");
            }
            self.add(thought, text.into(), on_piece);
        }
        let (thought, text) = self.marked.sort(delta["content"].as_str().unwrap_or_default());
        self.add(thought, text, on_piece);
        for (position, call) in delta["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let word = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            let (id, name) = (word(&call["id"]), word(&call["function"]["name"]));
            let index = call["index"].as_u64().unwrap_or(position as u64);
            // Some servers give all of them the same number, or none, and only the name says that another one begins.
            let is_another = |begun: &Written| {
                !name.is_empty()
                    && !begun.name.is_empty()
                    && match id.is_empty() || begun.id.is_empty() {
                        true => begun.is_whole(),
                        false => id != begun.id,
                    }
            };
            let begun = self.calls.iter().rposition(|begun| begun.index == index);
            let at = begun.filter(|at| !is_another(&self.calls[*at])).unwrap_or_else(|| {
                self.calls.push(Written { index, ..Written::default() });
                self.calls.len() - 1
            });
            let begun = &mut self.calls[at];
            if call["extra_content"].is_object() {
                begun.extra = Some(call["extra_content"].clone());
            }
            if begun.id.is_empty() {
                begun.id = id;
            }
            if begun.name.is_empty() && !name.is_empty() {
                on_piece(Piece::Call(name.clone()));
                begun.name = name;
            }
            if let Some(piece) = call["function"]["arguments"].as_str().filter(|piece| !piece.is_empty()) {
                begun.input.push_str(piece);
                on_piece(Piece::Input(piece.into()));
            }
        }
        Ok(())
    }

    fn add(&mut self, thinking: String, text: String, on_piece: &mut impl FnMut(Piece)) {
        if !thinking.is_empty() {
            self.thinking.push_str(&thinking);
            on_piece(Piece::Thinking(thinking));
        }
        if !text.is_empty() {
            self.text.push_str(&text);
            on_piece(Piece::Text(text));
        }
    }

    /// OpenRouter sends each of them in pieces, which have the same number.
    fn add_detail(&mut self, piece: &Value) {
        let is_more = |last: &&mut Value| {
            last["type"] == piece["type"] && last["index"] == piece["index"] && last["type"] != "reasoning.encrypted"
        };
        let Some(last) = self.details.last_mut().filter(is_more) else { return self.details.push(piece.clone()) };
        for (name, value) in piece.as_object().into_iter().flatten().filter(|(_, value)| !value.is_null()) {
            last[name] = match (last[name].as_str(), value.as_str()) {
                (Some(before), Some(more)) if ["text", "summary"].contains(&name.as_str()) => {
                    format!("{before}{more}").into()
                }
                _ => value.clone(),
            };
        }
    }

    fn end(mut self, model: &Model) -> Result<Reply> {
        let mut own = Vec::new();
        match self.thoughts_as {
            _ if !self.details.is_empty() => own.push(json!({ "reasoning_details": self.details })),
            Some("content") => {
                let chunk = |text: &str| json!({ "type": "text", "text": text });
                let thoughts = json!({ "type": "thinking", "thinking": [chunk(&self.thinking)] });
                let text = (!self.text.is_empty()).then(|| chunk(&self.text));
                own.push(json!({ "content": Vec::from_iter([thoughts].into_iter().chain(text)) }));
            }
            Some(name) => own.push(json!({ name: self.thinking })),
            None => {}
        }
        let (thinking, text) = std::mem::take(&mut self.marked).rest();
        self.add(thinking, text, &mut |_| {});
        let stop = match self.finish.as_deref() {
            None => return Err(Error::unavailable("the connection ended in the middle of the answer")),
            Some("length") => Stop::Length,
            Some("content_filter") => Stop::Refused,
            // Some servers say "stop" although there are calls.
            Some(_) if !self.calls.is_empty() => Stop::Calls,
            Some(_) => Stop::Done,
        };
        let mut parts = Vec::new();
        if !self.thinking.trim().is_empty() {
            parts.push(Part::Thinking { text: self.thinking.trim().into() });
        }
        if !self.text.trim().is_empty() {
            parts.push(Part::Text { text: self.text.trim().into() });
        }
        for (number, Written { id, name, input, extra, .. }) in self.calls.into_iter().enumerate() {
            let id = if id.is_empty() { format!("call_{number}") } else { id };
            own.extend(extra.map(|extra| json!({ "id": id, "extra_content": extra })));
            let input = parse_input(&input, stop == Stop::Length);
            parts.push(Part::Call(ToolCall { id, name, input }));
        }
        let original = (!own.is_empty()).then(|| Original {
            protocol: Protocol::OpenAiChat,
            model: model.name.clone(),
            content: own,
            container: None,
        });
        Ok(Reply { parts, stop, usage: self.usage, original })
    }
}

/// Mistral only takes ids of nine letters or digits. The same id always becomes the same short one.
fn short_id(id: &str) -> String {
    const LENGTH: usize = 9;
    if id.len() == LENGTH && id.chars().all(|sign| sign.is_ascii_alphanumeric()) {
        return id.into();
    }
    // FNV-1a, which will still be the same in other versions of the hub.
    let mix = |hash: u64, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
    let mut hash = id.bytes().fold(0xcbf2_9ce4_8422_2325, mix);
    let sign = |_| {
        let sign = char::from_digit((hash % 36) as u32, 36).unwrap_or_default();
        hash /= 36;
        sign
    };
    (0..LENGTH).map(sign).collect()
}

/// Tells the thoughts of a model from its text where a server leaves both in one, with the marks that the model has made.
#[derive(Default)]
enum Marked {
    /// Nothing has come yet that says which of them it is.
    #[default]
    Nothing,
    /// The beginning, which may still become the mark.
    Beginning(String),
    /// Thoughts, and the end of them that may still become the mark.
    Thinking(String),
    Text,
}

impl Marked {
    const BEGINS: &str = "<think>";
    const ENDS: &str = "</think>";

    /// The thoughts and the text in a piece, as far as they are certain.
    fn sort(&mut self, piece: &str) -> (String, String) {
        if piece.is_empty() {
            return Default::default();
        }
        match std::mem::replace(self, Self::Text) {
            Self::Text => (String::new(), piece.into()),
            Self::Nothing => {
                *self = Self::Beginning(String::new());
                self.sort(piece)
            }
            Self::Beginning(before) => {
                let all = before + piece;
                let words = all.trim_start();
                if let Some(thoughts) = words.strip_prefix(Self::BEGINS) {
                    *self = Self::Thinking(String::new());
                    return self.sort(thoughts);
                }
                if Self::BEGINS.starts_with(words) {
                    *self = Self::Beginning(all);
                    return Default::default();
                }
                (String::new(), all)
            }
            Self::Thinking(before) => {
                let mut all = before + piece;
                if let Some((thoughts, text)) = all.split_once(Self::ENDS) {
                    return (thoughts.into(), text.trim_start().into());
                }
                let is_end = |at: &usize| all.is_char_boundary(*at) && Self::ENDS.starts_with(&all[*at..]);
                let end = (all.len().saturating_sub(Self::ENDS.len())..all.len()).find(is_end).unwrap_or(all.len());
                *self = Self::Thinking(all.split_off(end));
                (all, String::new())
            }
        }
    }

    /// What was still uncertain when the answer ended.
    fn rest(self) -> (String, String) {
        match self {
            Self::Beginning(text) => (String::new(), text),
            Self::Thinking(thoughts) => (thoughts, String::new()),
            Self::Nothing | Self::Text => Default::default(),
        }
    }
}

fn body(model: &Model, request: &Request<'_>, wants: Wants) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": request.system })];
    let all = all_messages(model, request.messages, wants);
    messages.extend(if wants.order { in_turns(all) } else { all });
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

fn all_messages(model: &Model, messages: &[Message], wants: Wants) -> Vec<Value> {
    let mut all = Vec::new();
    let mut pictures = Vec::new();
    for (at, one) in messages.iter().enumerate() {
        // Many refuse an answer with nothing in it, which happens.
        if !matches!(one, Message::Assistant(reply) if reply.text().is_empty() && reply.calls().next().is_none()) {
            all.push(message(model, one, wants));
        }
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

/// Puts messages into the order that Mistral and many templates insist on: the person and the model take turns, and after the
/// results of its calls it is the model's turn. The ids of calls are short.
fn in_turns(messages: Vec<Value>) -> Vec<Value> {
    let mut all: Vec<Value> = Vec::new();
    for mut message in messages {
        for id in message["tool_calls"].as_array_mut().into_iter().flatten().map(|call| &mut call["id"]) {
            *id = short_id(id.as_str().unwrap_or_default()).into();
        }
        if let Some(id) = message["tool_call_id"].as_str() {
            message["tool_call_id"] = short_id(id).into();
        }
        let before = all.last_mut().filter(|_| message["role"] == "user");
        match before.as_ref().and_then(|before| before["role"].as_str()) {
            Some("tool") => all.push(json!({ "role": "assistant", "content": "I have read the results." })),
            Some("user") => {
                if let Some(before) = before {
                    before["content"] = joined(before["content"].take(), message["content"].take());
                }
                continue;
            }
            _ => {}
        }
        all.push(message);
    }
    all
}

/// Two contents of messages as one.
fn joined(first: Value, second: Value) -> Value {
    let list = |content: Value| match content {
        Value::Array(parts) => parts,
        text => vec![json!({ "type": "text", "text": text })],
    };
    match (&first, &second) {
        (Value::String(first), Value::String(second)) => format!("{first}\n\n{second}").into(),
        _ => list(first).into_iter().chain(list(second)).collect(),
    }
}

fn picture(Picture { media_type, data }: &Picture) -> Value {
    json!({ "type": "image_url", "image_url": { "url": format!("data:{media_type};base64,{data}") } })
}

fn message(model: &Model, message: &Message, wants: Wants) -> Value {
    match message {
        Message::User { content } => {
            let texts: Option<Vec<&str>> = content
                .iter()
                .map(|content| if let Content::Text { text } = content { Some(text.as_str()) } else { None })
                .collect();
            let content: Value = match texts {
                // Some servers only accept a list for models that can see.
                Some(texts) => texts.join("\n").into(),
                None => content
                    .iter()
                    .map(|content| match content {
                        Content::Text { text } => json!({ "type": "text", "text": text }),
                        Content::Image { media_type, data } => {
                            picture(&Picture { media_type: media_type.clone(), data: data.clone() })
                        }
                    })
                    .collect(),
            };
            json!({ "role": "user", "content": content })
        }
        Message::Assistant(reply) => {
            let calls: Vec<_> = reply
                .calls()
                .map(|call| {
                    let function = json!({ "name": call.name, "arguments": call.written_input().to_string() });
                    let mut written = json!({ "id": call.id, "type": "function", "function": function });
                    let signed = reply.original_for(model).and_then(|all| all.iter().find(|one| one["id"] == *call.id));
                    if let Some(signed) = signed {
                        written["extra_content"] = signed["extra_content"].clone();
                    }
                    written
                })
                .collect();
            let mut message = json!({ "role": "assistant", "content": reply.text() });
            // Only the model that had these thoughts gets them back.
            let own = reply.original_for(model).into_iter().flatten().filter(|one| one["id"].is_null());
            for (name, thoughts) in own.filter_map(Value::as_object).flatten() {
                // Its content is in the standard, whatever it is made of.
                if wants.thoughts || !wants.order || name == "content" {
                    message[name] = thoughts.clone();
                }
            }
            if wants.thoughts
                && ["reasoning_content", "reasoning", "reasoning_details"].iter().all(|name| message[*name].is_null())
            {
                // It does not have to be more than a space.
                message["reasoning_content"] = " ".into();
            }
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

    fn some_model(address: &str) -> Model {
        let base_url = Some(address.to_owned());
        let protocol = Protocol::OpenAiChat;
        Model {
            endpoint: Endpoint { protocol, base_url, api_key: None, plan: false, passes_on: false },
            name: "some".into(),
            context_window: 100_000,
            max_output: 8000,
            effort: Effort::Low,
            web_search: false,
            price: None,
        }
    }

    /// The whole answer after these pieces, and all that people saw of it while it came.
    fn heard(deltas: &[Value]) -> (Reply, String) {
        let (mut answer, mut seen) = (Answer::default(), String::new());
        for delta in deltas {
            let event = json!({ "choices": [{ "delta": delta }] });
            let see = |piece| seen.extend(if let Piece::Text(text) = piece { Some(text) } else { None });
            answer.hear(&event, &mut { see }).unwrap();
        }
        answer.hear(&json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }), &mut |_| {}).unwrap();
        (answer.end(&some_model("http://127.0.0.1:8080/v1")).unwrap(), seen)
    }

    fn begins(index: Option<u64>, id: &str, name: &str, input: &str) -> Value {
        json!({ "tool_calls": [{ "index": index, "id": id, "function": { "name": name, "arguments": input } }] })
    }

    #[test]
    fn calls_stay_apart_however_a_server_counts_them() {
        let calls = |deltas: &[Value]| -> Vec<(String, String)> {
            heard(deltas).0.calls().map(|call| (call.name.clone(), call.input.to_string())).collect()
        };
        let two = [("look", r#"{"at":1}"#), ("say", "{}")].map(|(name, input)| (name.to_owned(), input.to_owned()));
        // As OpenAI does it, in pieces.
        let more =
            |index: u64, input: &str| json!({ "tool_calls": [{ "index": index, "function": { "arguments": input } }] });
        let pieces = [
            begins(Some(0), "call_abcdefg", "look", ""),
            more(0, "{\"at\""),
            begins(Some(1), "call_hijklmn", "say", ""),
            more(0, ":1}"),
        ];
        assert_eq!(calls(&pieces), two);
        // Without numbers, or with the same one for all of them.
        for index in [None, Some(0)] {
            for ids in [["call_abcdefg", "call_hijklmn"], ["", ""]] {
                let whole = [begins(index, ids[0], "look", r#"{"at":1}"#), begins(index, ids[1], "say", "")];
                assert_eq!(calls(&whole), two, "{index:?} {ids:?}");
            }
        }
        // Some say the name again with each piece, or make a new id for it.
        let again = [begins(Some(0), "", "look", "{\"at\""), begins(Some(0), "", "look", ":1}")];
        assert_eq!(calls(&again), two[..1]);
        let ids = [begins(Some(0), "call_abcdefg", "look", "{\"at\""), begins(Some(0), "call_other", "", ":1}")];
        assert_eq!(calls(&ids), two[..1]);
    }

    #[test]
    fn thoughts_go_back_to_the_model_that_had_them() {
        let call = begins(Some(0), "call_abcdefg", "look", "{}");
        let sent = |deltas: &[Value], name: &str, wants| {
            let reply = Message::Assistant(heard(deltas).0);
            message(&Model { name: name.into(), ..some_model("https://api.deepseek.com") }, &reply, wants)
        };
        let usual = Wants::default();
        for name in ["reasoning_content", "reasoning"] {
            let deltas = [json!({ name: "I should " }), json!({ name: "look" }), call.clone()];
            assert_eq!(sent(&deltas, "some", usual)[name], "I should look");
            assert_eq!(sent(&deltas, "other", usual).get(name), None);
            let in_order = Wants { order: true, ..usual };
            assert_eq!(sent(&deltas, "some", in_order).get(name), None);
        }
        // Whoever insists on thoughts gets a space where there are none.
        let all = Wants { thoughts: true, ..usual };
        let deltas = [json!({ "reasoning_content": "I should look" }), call.clone()];
        assert_eq!(sent(&deltas, "some", all)["reasoning_content"], "I should look");
        assert_eq!(sent(&deltas, "other", all)["reasoning_content"], " ");
        // Mistral has them in its content, and the text begins there too.
        let chunk = |text: &str| json!({ "type": "text", "text": text });
        let thoughts = |text: &str| json!({ "type": "thinking", "thinking": [chunk(text)] });
        let deltas = [
            json!({ "content": [thoughts("I should ")] }),
            json!({ "content": [thoughts("look"), chunk("It is ")] }),
            json!({ "content": "blue." }),
        ];
        assert_eq!(heard(&deltas).0.text(), "It is blue.");
        for wants in [usual, Wants { order: true, ..usual }] {
            assert_eq!(
                sent(&deltas, "some", wants)["content"],
                json!([thoughts("I should look"), chunk("It is blue.")])
            );
            assert_eq!(sent(&deltas, "other", wants)["content"], "It is blue.");
        }
        let piece = |index: u64, text: &str, signature: Option<&str>| {
            let detail = json!({ "type": "reasoning.text", "index": index, "text": text, "signature": signature });
            json!({ "reasoning": text, "reasoning_details": [detail] })
        };
        let deltas = [piece(0, "I should", None), piece(0, " look", Some("abc")), piece(1, "Now", None), call];
        let sent = sent(&deltas, "some", usual);
        assert_eq!(sent.get("reasoning"), None);
        assert_eq!(
            sent["reasoning_details"],
            json!([
                { "type": "reasoning.text", "index": 0, "text": "I should look", "signature": "abc" },
                { "type": "reasoning.text", "index": 1, "text": "Now", "signature": null },
            ])
        );
    }

    #[test]
    fn a_refused_request_is_tried_in_another_form() {
        let usual = Wants::default();
        let (thoughts, order) = (Wants { thoughts: true, ..usual }, Wants { order: true, ..usual });
        let both = Wants { order: true, thoughts: true };
        let missing =
            Error::Rejected("The reasoning_content in the thinking mode must be passed back to the API.".into());
        assert_eq!(usual.after(&missing), Some(thoughts));
        assert_eq!(thoughts.after(&missing), Some(both));
        assert_eq!(both.after(&missing), None);
        let turns = Error::Rejected("Unexpected role 'user' after role 'tool'".into());
        assert_eq!(usual.after(&turns), Some(order));
        let template = Error::unavailable("Jinja Exception: Conversation roles must alternate user/assistant");
        assert_eq!(usual.after(&template), Some(order));
        assert_eq!(usual.after(&Error::unavailable("Overloaded")), None);
        assert_eq!(usual.after(&Error::TooLong), None);
    }

    #[test]
    fn what_a_strict_service_gets_is_in_turns() {
        let answer = |parts: Vec<Part>| {
            Message::Assistant(Reply { parts, stop: Stop::Calls, usage: Usage::default(), original: None })
        };
        let person = |texts: &[&str]| Message::User {
            content: texts.iter().map(|text| Content::Text { text: (*text).into() }).collect(),
        };
        let broken =
            ToolCall { id: "toolu_01A09q90qw90lq917835lq9".into(), name: "look".into(), input: json!("{\"at\": ") };
        let result = Message::Tool {
            call_id: broken.id.clone(),
            name: broken.name.clone(),
            output: "Nothing".into(),
            is_error: true,
            pictures: vec![],
            opens: vec![],
        };
        let messages = [
            person(&["[Background]"]),
            person(&["[Monday]", "Hello"]),
            answer(vec![]),
            person(&["Go on"]),
            answer(vec![Part::Call(broken.clone())]),
            result,
            person(&["Wait"]),
        ];
        let request = Request { messages: &messages, ..Request::default() };
        let model = some_model("http://127.0.0.1:8080/v1");
        let in_order = Wants { order: true, ..Wants::default() };
        let sent = |wants| -> Vec<(String, String)> {
            let body = body(&model, &request, wants);
            let one = |one: &Value| (one["role"].as_str().unwrap().into(), one["content"].as_str().unwrap().into());
            body["messages"].as_array().unwrap()[1..].iter().map(one).collect()
        };
        let as_said = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            all.iter().map(|(role, text)| ((*role).into(), (*text).into())).collect()
        };
        assert_eq!(
            sent(Wants::default()),
            as_said(&[
                ("user", "[Background]"),
                ("user", "[Monday]\nHello"),
                ("user", "Go on"),
                ("assistant", ""),
                ("tool", "Nothing"),
                ("user", "Wait"),
            ])
        );
        assert_eq!(
            sent(in_order),
            as_said(&[
                ("user", "[Background]\n\n[Monday]\nHello\n\nGo on"),
                ("assistant", ""),
                ("tool", "Nothing"),
                ("assistant", "I have read the results."),
                ("user", "Wait"),
            ])
        );
        for wants in [Wants::default(), in_order] {
            let body = body(&model, &request, wants);
            let find = |key: &str| body["messages"].as_array().unwrap().iter().find(|one| !one[key].is_null()).unwrap();
            let asked = &find("tool_calls")["tool_calls"][0];
            assert_eq!(asked["id"], find("tool_call_id")["tool_call_id"]);
            assert_eq!(asked["id"] == *broken.id, !wants.order);
            assert_eq!(asked["id"].as_str().unwrap().len() == 9, wants.order);
            let input = asked["function"]["arguments"].as_str().unwrap();
            assert_eq!(serde_json::from_str::<Value>(input).unwrap(), json!({ "input": "{\"at\": " }));
        }
    }

    #[test]
    fn thoughts_that_a_server_leaves_in_the_text_are_none_of_the_answer() {
        let text = |pieces: &[&str]| {
            let deltas: Vec<Value> = pieces.iter().map(|piece| json!({ "content": piece })).collect();
            let (reply, seen) = heard(&deltas);
            assert_eq!(seen.trim(), reply.text(), "{pieces:?}");
            let thought = reply.parts.iter().find_map(|part| match part {
                Part::Thinking { text } => Some(text.clone()),
                _ => None,
            });
            (thought.unwrap_or_default(), reply.text())
        };
        let both = ("A < b, I think".to_owned(), "Yes".to_owned());
        assert_eq!(text(&["<think>A < b, I think</think>\n\nYes"]), both);
        assert_eq!(text(&["\n<th", "ink>\nA <", " b, I think</", "thi", "nk>", "\n\nY", "es"]), both);
        assert_eq!(text(&["Write <think> before", " it"]), (String::new(), "Write <think> before it".into()));
        assert_eq!(text(&["<b>", "Bold"]), (String::new(), "<b>Bold".into()));
    }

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
        assert_eq!(message(&model("gemini"), &reply, Wants::default())["tool_calls"][0]["extra_content"], signed);
        assert_eq!(message(&model("other"), &reply, Wants::default())["tool_calls"][0].get("extra_content"), None);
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
            let body = body(&model, &Request { max_thinking, ..Request::default() }, Wants::default());
            [body["reasoning_effort"].clone(), body["reasoning_budget_tokens"].clone()]
        };
        let (home, outside) = ("http://127.0.0.1:8080/v1", "https://models.example/v1");
        assert_eq!(sent(home, Some(0)), [json!("none"), json!(null)]);
        assert_eq!(sent(home, Some(3000)), [json!(null), json!(3000)]);
        assert_eq!(sent(home, None), [json!(null), json!(null)]);
        assert_eq!(sent(outside, Some(0)), [json!(null), json!(null)]);
    }
}
