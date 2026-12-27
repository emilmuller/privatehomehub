//! What a step of the AI did on the way to its result. It grows while the step runs, so that people can see what is going
//! on, and stays with the result, so that they can look it up later.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{AiChoice, Made};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// In the order in which they began.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acts: Vec<Act>,
    /// What the step does, for one whose title cannot say it before it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The name of what it works on, such as the subject of an email. For steps that only find out while they run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// How long the step took, once it is over. Waiting for a person doesn't count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milliseconds: Option<u64>,
    /// How long it waited for a person before that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited: Option<u64>,
    /// The whole output, when it was too long for the AI and only a part went there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<Kept>,
}

/// One thing that a step did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Act {
    #[serde(flatten)]
    pub did: Did,
    /// How many milliseconds after the step it began.
    pub at: u64,
    /// How many milliseconds it took. None while it goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took: Option<u64>,
    /// Why it didn't work, in words for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "did", rename_all = "snake_case")]
pub enum Did {
    /// Gave a part of the work to a model. What the model does for it comes after this, until the next one is asked.
    Asked {
        by: AiChoice,
        /// What it took, once the model has answered.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<Made>,
        /// Everything that the model got to read and what it wrote, as a
        /// [`ModelRequest`](crate::activity::ModelRequest) in JSON.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<Kept>,
    },
    /// What that model thought, as far as its provider shows it.
    Thought { text: String },
    /// Searched the web for each of these. Empty until the words are known.
    Searched {
        /// Who runs the search, such as `Anthropic`.
        with: String,
        queries: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pages: Vec<WebPage>,
    },
    Opened {
        page: WebPage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Kept>,
    },
    /// Looked for a text on a page.
    LookedFor { text: String, page: WebPage },
    /// Did something on the page that is open, such as `Select “Search”`. Afterwards, the page is where that led.
    Used {
        what: String,
        page: WebPage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Kept>,
    },
    /// Ran a program that a model wrote.
    Ran { program: String },
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPage {
    pub address: String,
    /// Empty when it isn't known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// How old it is, as the search says it, such as `April 30, 2026`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<String>,
    /// The words on it that an answer is based on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<String>,
}

/// Something that is too large for a conversation. Apps load it when somebody wants to see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub id: Uuid,
    pub media_type: String,
    /// In bytes.
    pub size: u64,
}

impl Record {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What is going on at this moment. Several things can be, and the newest one says most.
    pub fn now(&self) -> Option<&Act> {
        self.acts.iter().rev().find(|act| act.took.is_none())
    }

    /// What the requests to models took that the step made itself.
    pub fn requests(&self) -> impl Iterator<Item = &Made> {
        self.acts.iter().filter_map(|act| match &act.did {
            Did::Asked { made, .. } => made.as_ref(),
            _ => None,
        })
    }

    /// What these requests cost. None if there weren't any.
    pub fn dollars(&self) -> Option<f64> {
        self.requests().fold(None, |sum, made| Some(sum.unwrap_or_default() + made.dollars))
    }

    /// Every page that it found or opened, each once. Those that an answer is based on know their words.
    pub fn pages(&self) -> Vec<WebPage> {
        let mut all: Vec<WebPage> = Vec::new();
        let pages = self.acts.iter().flat_map(|act| match &act.did {
            Did::Searched { pages, .. } => pages.as_slice(),
            Did::Opened { page, .. } | Did::LookedFor { page, .. } | Did::Used { page, .. } => {
                std::slice::from_ref(page)
            }
            _ => &[],
        });
        for page in pages.filter(|page| !page.address.is_empty()) {
            match all.iter_mut().find(|known| known.address == page.address) {
                Some(known) => {
                    if known.title.is_empty() {
                        known.title.clone_from(&page.title);
                    }
                    known.quotes.extend(
                        page.quotes.iter().filter(|quote| !known.quotes.contains(quote)).cloned().collect::<Vec<_>>(),
                    );
                }
                None => all.push(page.clone()),
            }
        }
        all
    }
}

impl WebPage {
    /// The name of the website, such as `bugaboo.com`.
    pub fn site(&self) -> &str {
        let rest = self.address.split_once("://").map_or(self.address.as_str(), |(_, rest)| rest);
        rest.split(['/', '?', '#']).next().unwrap_or(rest).trim_start_matches("www.")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn act(did: Did, took: Option<u64>) -> Act {
        Act { did, at: 0, took, problem: None }
    }

    #[test]
    fn each_page_counts_once() {
        let page = |address: &str, quote: Option<&str>| WebPage {
            address: address.into(),
            quotes: quote.map(str::to_owned).into_iter().collect(),
            ..WebPage::default()
        };
        let search = |pages| Did::Searched { with: "Anthropic".into(), queries: vec!["price".into()], pages };
        let record = Record {
            acts: vec![
                act(search(vec![page("https://www.a.example/x", None), page("https://b.example", None)]), Some(1)),
                act(search(vec![page("https://www.a.example/x", Some("479 €"))]), None),
            ],
            ..Record::default()
        };
        let pages = record.pages();
        assert_eq!(pages.iter().map(WebPage::site).collect::<Vec<_>>(), ["a.example", "b.example"]);
        assert_eq!(pages[0].quotes, ["479 €"]);
        assert_eq!(record.now(), record.acts.last());
        assert_eq!(record.dollars(), None);
    }

    #[test]
    fn what_a_newer_hub_does_is_no_problem() {
        let new = json!({ "acts": [{ "did": "flew", "at": 3, "how": "high" }] });
        let record: Record = serde_json::from_value(new).unwrap();
        assert_eq!((record.acts[0].did.clone(), record.acts[0].at), (Did::Unknown, 3));
        let old = serde_json::to_value(act(Did::Ran { program: "1".into() }, None)).unwrap();
        assert_eq!(old, json!({ "did": "ran", "program": "1", "at": 0 }));
    }
}
