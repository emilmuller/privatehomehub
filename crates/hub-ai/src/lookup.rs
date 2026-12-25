//! What a provider does on the web by itself while it answers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Protocol, Reply, claude, responses};

/// One thing that it did there. It is reported when it begins, and again with the same `id` when more is known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lookup {
    pub id: String,
    pub what: LookupKind,
    pub done: bool,
    /// What it found, best first.
    pub pages: Vec<Page>,
    /// Why it found nothing, in words for people.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookupKind {
    /// Searches the web for each of these. Empty until the model has written them.
    Search(Vec<String>),
    /// Opens the page at this address.
    Open(String),
    /// Looks for a text on a page that it has opened.
    Find { address: String, text: String },
    /// Runs a program that searches, or picks out what matters from what was found.
    Program(String),
}

impl Default for LookupKind {
    fn default() -> Self {
        Self::Search(Vec::new())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub address: String,
    /// Empty when the provider doesn't say it.
    #[serde(default)]
    pub title: String,
    /// How old it is, as the provider says it, such as `April 30, 2026`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<String>,
}

/// A page that something in an answer is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cite {
    pub page: Page,
    /// The words of the page, when the provider says which.
    pub quote: String,
}

impl Lookup {
    /// Adds what is known now. What only came with an earlier report stays.
    pub fn update(&mut self, newer: Self) {
        if newer.what != LookupKind::default() {
            self.what = newer.what;
        }
        self.done |= newer.done;
        if !newer.pages.is_empty() {
            self.pages = newer.pages;
        }
        self.problem = newer.problem.or(self.problem.take());
    }
}

impl Reply {
    /// Which pages the provider says that the answer is from, in the order of the text.
    pub fn cites(&self) -> Vec<Cite> {
        match &self.original {
            Some(original) if original.protocol == Protocol::Claude => claude::cites(&original.content),
            Some(original) if original.protocol == Protocol::OpenAi => responses::cites(&original.content),
            _ => Vec::new(),
        }
    }

    /// The text, with a link behind everything that is from a page.
    pub fn linked_text(&self) -> String {
        match &self.original {
            Some(original) if original.protocol == Protocol::Claude => claude::linked(&original.content),
            // OpenAI writes them into the text by itself.
            _ => self.text(),
        }
    }
}

/// Markdown for a link that shows the name of the website.
pub(crate) fn link(address: &str) -> Option<String> {
    let rest = address.split_once("://").filter(|(scheme, _)| matches!(*scheme, "http" | "https"))?.1;
    let host = rest.split(['/', '?', '#']).next().filter(|host| !host.is_empty())?;
    if address.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let address = address.replace('(', "%28").replace(')', "%29");
    Some(format!("[{}]({address})", host.trim_start_matches("www.").replace(['[', ']'], "")))
}

pub(crate) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_owned()
}
