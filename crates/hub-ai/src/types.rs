use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Lookup, Price};

/// The language a server speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// Anthropic's Messages API. Also spoken by Ollama and llama.cpp.
    Claude,
    /// OpenAI's Responses API.
    OpenAi,
    /// OpenAI's older Chat Completions, which practically every local server speaks.
    OpenAiChat,
}

/// Where models run.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub protocol: Protocol,
    /// Such as `http://localhost:11434/v1`. The provider's own address when empty.
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    /// The key belongs to somebody's subscription with this provider, such as ChatGPT Plus. Nobody pays for each answer
    /// then, and not everything else that the provider has is allowed.
    #[serde(default)]
    pub plan: bool,
    /// Whoever answers there passes the questions on to a service outside.
    #[serde(default)]
    pub passes_on: bool,
}

impl std::fmt::Debug for Endpoint {
    /// Leaves out the key, so that it cannot end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint").field("protocol", &self.protocol).field("base_url", &self.base_url).finish()
    }
}

impl Endpoint {
    /// Whether this is the provider's own service, which has features that compatible servers lack.
    pub fn is_original(&self) -> bool {
        self.base_url.is_none() || self.plan
    }

    /// Whether it runs on a computer at home, so that nothing it reads leaves the house.
    pub fn is_at_home(&self) -> bool {
        !self.passes_on && self.base_url.as_deref().is_some_and(hub_internet::is_at_home)
    }

    /// Where a program at home speaks its own language, next to that of OpenAI.
    pub(crate) fn own_address(&self) -> Option<Self> {
        let address = self.base_url.as_deref().filter(|_| self.is_at_home())?;
        let root = address.trim_end_matches('/').strip_suffix("/v1")?;
        Some(Self { base_url: Some(root.into()), ..self.clone() })
    }
}

/// So many tokens a model at home gets to read at first. Many could read far more, but not with the memory of a computer at
/// home.
pub const USUAL_WINDOW: u32 = 32_000;

/// How much the model should think before it answers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    #[default]
    Medium,
    High,
    /// The provider's name for "a lot more than high".
    XHigh,
}

impl Effort {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub endpoint: Endpoint,
    pub name: String,
    /// How many tokens fit into one request, the answer included.
    pub context_window: u32,
    /// The longest answer to ask for.
    pub max_output: u32,
    #[serde(default)]
    pub effort: Effort,
    /// Whether to offer the provider's own web search. Only the providers' own services have one.
    #[serde(default)]
    pub web_search: bool,
    /// What the provider charges, when the owner or the provider said so.
    #[serde(default)]
    pub price: Option<Price>,
}

impl Model {
    /// Whether nothing that it reads leaves the house.
    pub fn is_at_home(&self) -> bool {
        self.endpoint.is_at_home() && !is_in_the_cloud(&self.name)
    }
}

/// Ollama offers models that run on its own servers through the same address as those on the computer, and only their
/// names tell. These are its rules.
fn is_in_the_cloud(name: &str) -> bool {
    let Some((_, tag)) = name.rsplit_once(':') else { return false };
    let tag = tag.trim().to_lowercase();
    tag == "cloud" || (tag.ends_with("-cloud") && !tag.contains('/'))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfferedModel {
    pub name: String,
    /// How the provider writes the name for people.
    pub title: Option<String>,
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
    pub price: Option<Price>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    /// JSON Schema of the input object.
    pub input: Value,
    /// The model only gets to see it once the result of another tool [opens](Message::Tool) it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_request: bool,
}

impl ToolDefinition {
    /// In characters.
    pub fn size(&self) -> usize {
        self.name.len() + self.description.len() + self.input.to_string().len()
    }
}

/// Everything the model gets to see.
///
/// Providers remember the beginning of a conversation and charge far less for it, and Claude ties its reasoning to it.
/// So between two requests of a conversation only ever add to the end.
#[derive(Debug, Clone, Copy, Default)]
pub struct Request<'a> {
    pub system: &'a str,
    pub tools: &'a [ToolDefinition],
    pub messages: &'a [Message],
    /// So many messages at the beginning are the same in other conversations, so that it is worth to remember them by
    /// themselves.
    pub shared: usize,
    /// What it is for, for the log. The model does not see it.
    pub job: &'static str,
    /// Stays the same for all requests of a conversation. Helps providers to find the remembered beginning.
    pub conversation: Option<&'a str>,
    /// Only short titles of what the model thinks about, but while it thinks. Summaries come when a thought is over.
    pub titles: bool,
    /// Less than the longest answer of the model, for jobs that need few words.
    pub max_output: Option<u32>,
    /// To answer at once. Only models at home get to know it, because small ones may think for minutes about something
    /// small and find no end. The others go by the effort.
    pub without_thinking: bool,
    /// To give the likeliest answer instead of rolling a die, for a decision between a few words. Only models at home get
    /// to know this as well. Providers don't let anyone choose that any more.
    pub without_chance: bool,
}

impl Request<'_> {
    /// The tools that the model knows by now, in the order in which they were given.
    pub fn known_tools(&self) -> impl Iterator<Item = &ToolDefinition> {
        let opened: HashSet<_> = opened(self.messages).collect();
        self.tools.iter().filter(move |tool| !tool.on_request || opened.contains(tool.name.as_str()))
    }

    pub(crate) fn longest(&self, model: &Model) -> u32 {
        self.max_output.map_or(model.max_output, |most| most.min(model.max_output))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        content: Vec<Content>,
    },
    Assistant(Reply),
    Tool {
        call_id: String,
        name: String,
        output: String,
        is_error: bool,
        /// Shown to the model together with the output.
        #[serde(default)]
        pictures: Vec<Picture>,
        /// Tools that the model can use from here on.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        opens: Vec<String>,
    },
}

/// Base64 data of a PNG, JPEG, GIF or WebP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub media_type: String,
    pub data: String,
}

/// The names of all tools that were opened in these messages.
pub fn opened(messages: &[Message]) -> impl Iterator<Item = &str> {
    let opened = messages.iter().filter_map(|message| match message {
        Message::Tool { opens, .. } => Some(opens),
        _ => None,
    });
    opened.flatten().map(String::as_str)
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Self::User { content: vec![Content::Text { text: text.into() }] }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
    },
    /// Base64 data of a PNG, JPEG, GIF or WebP.
    Image {
        media_type: String,
        data: String,
    },
}

/// A complete message by the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub parts: Vec<Part>,
    pub stop: Stop,
    #[serde(default)]
    pub usage: Usage,
    /// The message exactly as the provider sent it. Going back to the same model it is sent like this, because it
    /// can hold reasoning that only this model can read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
}

impl AsRef<Reply> for Reply {
    fn as_ref(&self) -> &Reply {
        self
    }
}

impl Reply {
    pub fn text(&self) -> String {
        let texts: Vec<_> = self
            .parts
            .iter()
            .filter_map(|p| if let Part::Text { text } = p { Some(text.as_str()) } else { None })
            .collect();
        texts.join("\n\n")
    }

    /// Whether the model neither said nor did anything. It may have thought.
    pub fn is_empty(&self) -> bool {
        self.text().trim().is_empty() && self.calls().next().is_none()
    }

    /// The call that the model was still writing when its answer became too long.
    pub fn cut_off(&self) -> Option<&ToolCall> {
        match self.parts.last() {
            Some(Part::Call(call)) if self.stop == Stop::Length && call.input.is_string() => Some(call),
            _ => None,
        }
    }

    /// Gives the call that was cut off an input that is complete, as if the model had written just that.
    pub fn complete(&mut self, input: Value) {
        let Some(id) = self.cut_off().map(|call| call.id.clone()) else { return };
        if let Some(original) = &mut self.original {
            for block in original.content.iter_mut() {
                match original.protocol {
                    Protocol::Claude if block["id"] == id => block["input"] = input.clone(),
                    Protocol::OpenAi if block["call_id"] == id => block["arguments"] = input.to_string().into(),
                    _ => {}
                }
            }
        }
        if let Some(Part::Call(call)) = self.parts.last_mut() {
            call.input = input;
        }
    }

    pub fn calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.parts.iter().filter_map(|p| if let Part::Call(call) = p { Some(call) } else { None })
    }

    /// Whether the provider still has something to do for this answer, such as a search that it did not finish. It goes
    /// on when nothing but the results of the other calls comes after the answer.
    pub fn waits_for_provider(&self) -> bool {
        self.original.as_ref().is_some_and(|original| {
            original.protocol == Protocol::Claude && crate::claude::unfinished(&original.content).next().is_some()
        })
    }

    pub(crate) fn original_for(&self, model: &Model) -> Option<&[Value]> {
        let original = self.original.as_ref()?;
        let same = original.model == model.name && original.protocol == model.endpoint.protocol;
        same.then_some(original.content.as_slice())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Original {
    pub protocol: Protocol,
    pub model: String,
    pub content: Vec<Value>,
    /// Where the provider ran programs for this answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    /// A summary of what the model thought, for people to read.
    Thinking {
        text: String,
    },
    Text {
        text: String,
    },
    /// Something the provider did on the web by itself.
    #[serde(alias = "provider")]
    Web(Lookup),
    Call(ToolCall),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// An object, or a text if what the model wrote is no valid JSON, or not yet.
    pub input: Value,
}

impl ToolCall {
    /// The input as it goes back to a model. Many services take nothing but an object, and would refuse the conversation
    /// from then on.
    pub(crate) fn written_input(&self) -> Value {
        match &self.input {
            Value::Object(_) => self.input.clone(),
            other => serde_json::json!({ "input": other }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// Said everything it wanted to say.
    Done,
    /// Waits for the results of its tool calls.
    Calls,
    /// Reached the longest answer allowed. See [`Reply::cut_off`] for what it was writing then.
    Length,
    /// The provider paused a long turn. Sending the conversation again continues it.
    Pause,
    /// The provider declined to answer.
    Refused,
    /// A person interrupted it.
    Interrupted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Tokens the model read, including the remembered ones.
    pub input: u64,
    /// The part of `input` the provider remembered from before.
    pub cached: u64,
    pub output: u64,
    /// Searches on the web that the provider did for the model, which it charges for.
    pub searches: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.input += other.input;
        self.cached += other.cached;
        self.output += other.output;
        self.searches += other.searches;
    }
}

/// A piece of an answer that is being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Thinking(String),
    Text(String),
    /// The model starts to write a tool call.
    Call(String),
    /// More of the input of that call, as unfinished JSON. The finished message has all of it.
    Input(String),
    /// The provider does something on the web by itself, or knows more about it.
    Web(Lookup),
}

/// Removes what only some JSON Schema readers understand.
pub(crate) fn plain_schema(schema: &Value) -> Value {
    let mut schema = schema.clone();
    if let Some(object) = schema.as_object_mut() {
        object.remove("$schema");
        object.remove("title");
        object.entry("properties").or_insert_with(|| Value::Object(Default::default()));
    }
    schema
}

/// Reads the input of a tool call. Small models sometimes write broken JSON, which the tool then reports to them.
/// Where an answer `is_cut_off`, even an empty input is not finished.
pub(crate) fn parse_input(text: &str, is_cut_off: bool) -> Value {
    if text.trim().is_empty() && !is_cut_off {
        return Value::Object(Default::default());
    }
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.into()))
}
