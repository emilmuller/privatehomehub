//! What a server says about itself: its tools, and how to use them.
//!
//! It is kept in a file for every person, so that the assistant knows its tools without asking every server first, and so
//! that their descriptions stay the same between two conversations. Then the models can remember them.

use std::{path::Path, sync::Arc, time::Duration};

use data_encoding::HEXLOWER;
use hub_protocol::connectors::Does;
use jiff::Timestamp;
use rmcp::{ServiceError, model::Tool};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::line::Line;

const MOST_TOOLS: usize = 300;
const LONGEST_ABOUT: usize = 4_000;
const LONGEST_INSTRUCTIONS: usize = 4_000;
/// The input of a tool, written as JSON.
const LONGEST_INPUT: usize = 60_000;
/// So long the hub believes a server that does not say how long.
const FRESH: Duration = Duration::from_secs(60 * 60);
/// A server may want to be asked every second, but nobody notices the difference.
const LEAST_FRESH: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    /// What the server calls itself.
    pub title: Option<String>,
    pub about: Option<String>,
    /// How to use it, for the AI.
    pub instructions: Option<String>,
    pub protocol: String,
    /// It speaks only the first way over HTTP.
    #[serde(default)]
    pub is_old: bool,
    /// By name.
    pub tools: Vec<Listed>,
    /// It also has things to read that no tool gives.
    #[serde(default)]
    pub has_resources: bool,
    pub read_at: Timestamp,
    /// In seconds.
    pub fresh_for: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub name: String,
    pub title: String,
    pub about: Option<String>,
    pub input: Value,
    pub does: Does,
    /// Reaches people or places outside of this service, as a search of the web does.
    #[serde(default)]
    pub is_open: bool,
    /// Changes whenever the server says something else about the tool.
    pub mark: String,
}

impl Listed {
    fn new(tool: Tool) -> Option<Self> {
        let input = Value::Object((*tool.input_schema).clone());
        let hints = tool.annotations.unwrap_or_default();
        let does = match (hints.read_only_hint, hints.destructive_hint) {
            (Some(true), _) => Does::Reads,
            (_, Some(false)) => Does::Adds,
            _ => Does::Changes,
        };
        let name = tool.name.into_owned();
        let written = serde_json::to_string(&input).ok().filter(|text| text.len() <= LONGEST_INPUT)?;
        let title = tool.title.or(hints.title).unwrap_or_else(|| words(&name));
        let about = tool.description.map(|about| cut(about.trim(), LONGEST_ABOUT)).filter(|about| !about.is_empty());
        let all = format!("{name}\n{title}\n{}\n{written}\n{does:?}", about.as_deref().unwrap_or_default());
        let mark = HEXLOWER.encode(&Sha256::digest(all)[..8]);
        Some(Self { name, title, about, input, does, is_open: hints.open_world_hint != Some(false), mark })
    }
}

impl Catalog {
    pub async fn read(line: &Line) -> Result<Self, ServiceError> {
        let server = line.server();
        let can = server.as_ref().map(|server| server.capabilities.clone()).unwrap_or_default();
        let _ = line.has_other_tools();
        let (tools, fresh) = if can.tools.is_some() {
            let list = line.peer().list_all_tools_with_cache_hint().await?;
            (list.items, list.ttl_ms.map(Duration::from_millis))
        } else {
            (Vec::new(), None)
        };
        let mut tools: Vec<Listed> = tools.into_iter().filter_map(Listed::new).take(MOST_TOOLS).collect();
        tools.sort_by(|one, other| one.name.cmp(&other.name));
        tools.dedup_by(|one, other| one.name == other.name);
        let us = server.as_ref().and_then(|server| server.server_info.clone());
        let text = |text: Option<String>, longest| text.map(|text| cut(text.trim(), longest)).filter(|t| !t.is_empty());
        Ok(Self {
            title: us.as_ref().and_then(|us| us.title.clone()),
            about: text(us.and_then(|us| us.description), 500),
            instructions: text(server.as_ref().and_then(|server| server.instructions.clone()), LONGEST_INSTRUCTIONS),
            protocol: server.map(|server| server.protocol_version.to_string()).unwrap_or_default(),
            is_old: line.is_old,
            tools,
            has_resources: can.resources.is_some(),
            read_at: Timestamp::now(),
            fresh_for: fresh.unwrap_or(FRESH).max(LEAST_FRESH).as_secs(),
        })
    }

    pub fn is_fresh(&self) -> bool {
        let age = Timestamp::now().as_second() - self.read_at.as_second();
        (0..i64::try_from(self.fresh_for).unwrap_or(i64::MAX)).contains(&age)
    }

    /// Whether the server says the same as before.
    pub fn is_same(&self, other: &Self) -> bool {
        (&self.tools, &self.instructions, &self.title) == (&other.tools, &other.instructions, &other.title)
    }

    pub fn open(file: &Path) -> Option<Arc<Self>> {
        serde_json::from_slice(&std::fs::read(file).ok()?).ok().map(Arc::new)
    }

    pub fn save(&self, file: &Path) {
        let written = serde_json::to_vec(self).map_err(std::io::Error::other);
        if let Err(error) = written.and_then(|text| hub_safe::write_file(file, &text)) {
            // It only has to ask the server again after the next start.
            tracing::warn!("The tools of a server can't be kept: {error}");
        }
    }
}

/// `Create issue` for `create_issue`.
pub fn words(name: &str) -> String {
    let mut words = String::new();
    let mut before = ' ';
    for c in name.chars() {
        if matches!(c, '_' | '-' | '.' | '/') {
            words.push(' ');
        } else if words.is_empty() {
            words.extend(c.to_uppercase());
        } else if c.is_uppercase() && before.is_lowercase() {
            words.push(' ');
            words.extend(c.to_lowercase());
        } else {
            words.push(c);
        }
        before = c;
    }
    words
}

fn cut(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}
