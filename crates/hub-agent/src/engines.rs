//! Searching the web without the help of a model's provider.
//!
//! Claude and OpenAI search the web themselves, and they are asked first. Every other model, and every moment in which
//! neither of the two answers, needs a search that belongs to the hub. The service that the owner chose comes first,
//! then Parallel, which needs no account, so there is always one.

use std::time::Duration;

use hub_protocol::ai::{SearchEngine, WebSearch, record::WebPage};
use hub_words::shortened;
use reqwest::{
    Client, RequestBuilder, StatusCode, Url,
    header::{ACCEPT, CONTENT_TYPE},
};
use serde_json::{Value, json};

use crate::tools::{Failure, cut};

const PATIENCE: Duration = Duration::from_secs(20);

/// Nobody reads further than this.
const MOST_HITS: usize = 10;

/// How much of one page is worth reading, and of all of them, in characters.
const LONGEST_PIECE: usize = 4_000;
const LONGEST_LIST: usize = 20_000;

/// Brave refuses longer ones.
const LONGEST_WORDS: usize = 400;
const MOST_WORDS: usize = 50;

const PARALLEL: &str = "https://mcp.parallel.ai/mcp";
const BRAVE: &str = "https://api.search.brave.com/res/v1/web/search";

/// A page that was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub address: String,
    pub title: String,
    /// As the service writes it, such as `2026-06-24`.
    pub date: Option<String>,
    /// What the page says about it.
    pub about: String,
}

impl Hit {
    /// None if the address is none that can be opened.
    fn new(address: &str, title: &str, date: Option<&str>, about: String) -> Option<Self> {
        let url = Url::parse(address).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
        Some(Self {
            address: url.into(),
            title: shortened(&plain(title), 120),
            date: date.map(|date| shortened(&plain(date), 40)).filter(|date| !date.is_empty()),
            about: cut(&about, LONGEST_PIECE),
        })
    }

    pub fn page(&self) -> WebPage {
        let (address, title) = (self.address.clone(), self.title.clone());
        WebPage { address, title, age: self.date.clone(), quotes: vec![] }
    }
}

/// What the other AI gets to read. The best pages come first, so the last ones are left out when it becomes too long.
pub fn listed(hits: &[Hit]) -> String {
    let mut list = String::new();
    for hit in hits {
        let date = hit.date.as_ref().map(|date| format!(" ({date})")).unwrap_or_default();
        let one = format!("# {}{date}\n{}\n{}\n\n", hit.title, hit.address, hit.about);
        if !list.is_empty() && list.chars().count() + one.chars().count() > LONGEST_LIST {
            break;
        }
        list.push_str(&one);
    }
    list.trim_end().to_owned()
}

/// A service that searches the web.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Engine {
    Brave { key: String },
    Searxng { address: String },
    Parallel,
}

/// Whom to ask, in this order, until one of them finds something.
pub fn in_order(search: &WebSearch) -> Vec<Engine> {
    let chosen = match search.engine {
        SearchEngine::Parallel => None,
        SearchEngine::Brave => search.key.clone().map(|key| Engine::Brave { key }),
        SearchEngine::Searxng => search.address.clone().map(|address| Engine::Searxng { address }),
    };
    chosen.into_iter().chain([Engine::Parallel]).collect()
}

impl Engine {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Brave { .. } => "Brave Search",
            Self::Searxng { .. } => "SearXNG",
            Self::Parallel => "Parallel",
        }
    }

    /// Everything that it gets to know. `queries` is never empty.
    pub fn hears(&self, question: &str, queries: &[String]) -> Vec<String> {
        match self {
            Self::Parallel => std::iter::once(question).chain(queries.iter().map(String::as_str)).fold(
                Vec::new(),
                |mut all, words| {
                    if !all.iter().any(|known| known == words) {
                        all.push(words.to_owned());
                    }
                    all
                },
            ),
            // They look for pages with all the words, so one search is all they understand.
            _ => queries.first().map(|words| short(words)).into_iter().collect(),
        }
    }
}

pub struct Engines {
    client: Client,
}

impl Engines {
    pub fn new() -> anyhow::Result<Self> {
        let client = Client::builder()
            .user_agent("Mozilla/5.0 (compatible; HomeHub)")
            .timeout(PATIENCE)
            // A key only ever goes to the service it is for.
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { client })
    }

    /// The best pages, the best one first. Empty if there are none. A child gets none that are only for adults.
    pub async fn find(
        &self,
        engine: &Engine,
        question: &str,
        queries: &[String],
        for_a_child: bool,
    ) -> Result<Vec<Hit>, Failure> {
        let words = queries.first().map(|words| short(words)).unwrap_or_default();
        let mut hits = match engine {
            Engine::Parallel => {
                let question = json!({ "objective": question, "search_queries": queries });
                let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": "web_search", "arguments": question } });
                let request = self.client.post(PARALLEL).header(CONTENT_TYPE, "application/json");
                let request = request.header(ACCEPT, "application/json, text/event-stream").body(call.to_string());
                in_parallel(&self.ask(request, engine).await?)?
            }
            Engine::Brave { key } => {
                let safe = if for_a_child { "strict" } else { "moderate" };
                let address = with(BRAVE, &[("q", &words), ("safesearch", safe)])?;
                let request = self.client.get(address).header("X-Subscription-Token", key);
                let answer = self.ask(request.header(ACCEPT, "application/json"), engine).await?;
                in_json(&answer, "/web/results", "description", "page_age")?
            }
            Engine::Searxng { address } => {
                let address = format!("{}/search", address.trim_end_matches('/'));
                let mut query = vec![("q", words.as_str()), ("format", "json")];
                // Otherwise it goes by its own settings.
                query.extend(for_a_child.then_some(("safesearch", "2")));
                let address = with(&address, &query)?;
                in_json(&self.ask(self.client.get(address), engine).await?, "/results", "content", "publishedDate")?
            }
        };
        hits.retain(|hit| !for_a_child || !hub_adult_sites::is_adult(&hit.address));
        hits.truncate(MOST_HITS);
        Ok(hits)
    }

    async fn ask(&self, request: RequestBuilder, engine: &Engine) -> Result<String, Failure> {
        let name = engine.name();
        let unreachable = |error: reqwest::Error| Failure(format!("{name} can't be reached: {}", error.without_url()));
        let response = request.send().await.map_err(unreachable)?;
        let status = response.status();
        let text = response.text().await.map_err(unreachable)?;
        match status {
            StatusCode::OK => Ok(text),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if matches!(engine, Engine::Searxng { .. }) => {
                Err(Failure("SearXNG refused the search. Add json to search.formats in its settings.yml".into()))
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::UNPROCESSABLE_ENTITY
                if matches!(engine, Engine::Brave { .. }) =>
            {
                Err(Failure("Brave Search didn't accept the API key".into()))
            }
            StatusCode::TOO_MANY_REQUESTS => {
                Err(Failure(format!("{name} doesn't accept more searches from this hub right now")))
            }
            status => Err(Failure(format!("{name} returned an error: {status}"))),
        }
    }
}

fn with(address: &str, query: &[(&str, &str)]) -> Result<Url, Failure> {
    Url::parse_with_params(address, query).map_err(|_| Failure(format!("{address} isn't a web address")))
}

fn short(words: &str) -> String {
    let words = words.split_whitespace().take(MOST_WORDS).collect::<Vec<_>>().join(" ");
    words.chars().take(LONGEST_WORDS).collect()
}

fn unreadable() -> Failure {
    Failure("The search service sent something unreadable".into())
}

fn in_json(answer: &str, at: &str, about: &str, date: &str) -> Result<Vec<Hit>, Failure> {
    let answer: Value = serde_json::from_str(answer).map_err(|_| unreadable())?;
    let results = answer.pointer(at).and_then(Value::as_array).into_iter().flatten();
    let text = |result: &Value, name: &str| result[name].as_str().unwrap_or_default().to_owned();
    let hit = |one| Hit::new(&text(one, "url"), &text(one, "title"), one[date].as_str(), plain(&text(one, about)));
    Ok(results.filter_map(hit).collect())
}

/// Reads the answer of an MCP server, which may come as a stream with one event.
fn in_parallel(answer: &str) -> Result<Vec<Hit>, Failure> {
    let answer = answer.lines().rev().find_map(|line| line.strip_prefix("data:")).unwrap_or(answer);
    let answer: Value = serde_json::from_str(answer).map_err(|_| unreadable())?;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str();
    if let Some(problem) = answer["error"]["message"].as_str().or(text.filter(|_| result["isError"] == true)) {
        return Err(Failure(format!("Parallel returned an error: {}", shortened(problem, 200))));
    }
    let found: Value = text.and_then(|text| serde_json::from_str(text).ok()).ok_or_else(unreadable)?;
    let results = found["results"].as_array().ok_or_else(unreadable)?;
    let hits = results.iter().filter_map(|one| {
        let pieces = one["excerpts"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let about = pieces.collect::<Vec<_>>().join("\n…\n");
        let title = one["title"].as_str().unwrap_or_default();
        Hit::new(one["url"].as_str()?, title, one["publish_date"].as_str(), about)
    });
    Ok(hits.collect())
}

/// A piece of a page without its tags, on one line.
fn plain(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut is_tag = false;
    let mut rest = html;
    while let Some(next) = rest.chars().next() {
        let mut length = next.len_utf8();
        match next {
            '<' if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') => is_tag = true,
            '>' if is_tag => is_tag = false,
            _ if is_tag => {}
            '&' => match entity(rest) {
                Some((meant, long)) => {
                    text.push(meant);
                    length = long;
                }
                None => text.push('&'),
            },
            other => text.push(other),
        }
        rest = &rest[length..];
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The character that the text begins with, and how long the text for it is.
fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.find(';').filter(|end| *end <= 10)?;
    let meant = match &text[1..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        number => {
            let number = number.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((meant, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks the real one. For when it may have changed: `cargo test -p hub-agent engines -- --ignored`.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn there_is_a_search_without_an_account() {
        let engines = Engines::new().unwrap();
        for engine in in_order(&WebSearch::default()) {
            let queries = ["public library oslo opening hours".to_owned()];
            let hits = engines.find(&engine, "When does the main public library in Oslo open?", &queries, false).await;
            let hits = hits.map_err(|problem| problem.0).unwrap();
            println!("{engine:?}: {}", listed(&hits));
            assert!(hits.len() > 3 && hits.iter().all(|hit| !hit.title.is_empty()), "{engine:?}: {hits:#?}");
        }
    }

    #[test]
    fn services_are_read() {
        let brave = r#"{"web":{"results":[{"url":"https://a.example/","title":"A","description":"<strong>B</strong> c",
            "page_age":"2026-04-30"},{"url":"javascript:alert(1)","title":"Bad"}]}}"#;
        let hits = in_json(brave, "/web/results", "description", "page_age").unwrap();
        assert_eq!(hits, [Hit::new("https://a.example/", "A", Some("2026-04-30"), "B c".into()).unwrap()]);
        assert_eq!(listed(&hits), "# A (2026-04-30)\nhttps://a.example/\nB c");
        assert_eq!(in_json("{}", "/results", "content", "date").unwrap(), []);
    }

    #[test]
    fn parallel_is_read() {
        let found = json!({ "results": [{ "url": "https://a.example/", "title": null, "publish_date": null,
            "excerpts": ["One", "Two"] }] });
        let answer = json!({ "result": { "content": [{ "type": "text", "text": found.to_string() }] } }).to_string();
        let hits = [Hit::new("https://a.example/", "", None, "One\n…\nTwo".into()).unwrap()];
        assert_eq!(in_parallel(&answer).unwrap(), hits);
        assert_eq!(in_parallel(&format!("event: message\ndata: {answer}\n\n")).unwrap(), hits);
        let refused = json!({ "result": { "isError": true, "content": [{ "type": "text", "text": "Slow down" }] } });
        assert!(in_parallel(&refused.to_string()).unwrap_err().0.contains("Slow down"));
        assert!(in_parallel("<html>").is_err());
    }

    #[test]
    fn the_chosen_one_comes_first() {
        let chosen = WebSearch { engine: SearchEngine::Brave, key: Some("k".into()), ..WebSearch::default() };
        let names: Vec<_> = in_order(&chosen).iter().map(Engine::name).collect();
        assert_eq!(names, ["Brave Search", "Parallel"]);
        assert_eq!(in_order(&WebSearch::default()), [Engine::Parallel]);
        let queries = ["a b".to_owned(), "c d".to_owned()];
        assert_eq!(Engine::Parallel.hears("a b", &queries), ["a b", "c d"]);
        assert_eq!(Engine::Searxng { address: String::new() }.hears("Why?", &queries), ["a b"]);
    }

    #[test]
    fn words_stay_short_enough() {
        assert_eq!(short(&"word ".repeat(80)).split(' ').count(), MOST_WORDS);
        assert_eq!(plain("1 < 2 &amp; 3 &unknown; <i>x</i>"), "1 < 2 & 3 &unknown; x");
    }
}
