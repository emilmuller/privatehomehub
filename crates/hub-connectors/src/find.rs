//! Finds servers for people who only know the name of a service: well-known ones, and those in the registry of MCP, where
//! everyone can publish a server. The registry checks that whoever publishes one has the domain or the GitHub account in
//! its name, and nothing else about it.

use std::{cmp::Reverse, sync::LazyLock, time::Duration};

use hub_agent_files::servers::{self, Server, Way};
use hub_internet::owner_of;
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::outside::Reach;

pub const REGISTRY: &str = "https://registry.modelcontextprotocol.io";

const PATIENCE: Duration = Duration::from_secs(10);
/// The registry finds what has the word anywhere in its name, so the right one can be far down.
const MOST_ASKED: usize = 60;
const MOST_FOUND: usize = 12;
/// Longer texts, or several lines, are no name to search for.
const LONGEST: usize = 60;
const MOST_ANSWER: usize = 2 * 1024 * 1024;

/// Where people keep the source code of servers.
const SHELVES: [&str; 5] = ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org", "raw.githubusercontent.com"];

/// A server with what else is known about it.
pub struct Found {
    pub server: Server,
    pub website: Option<String>,
    /// Who published it, as far as the registry has checked that: a domain or a GitHub account.
    pub publisher: Option<String>,
    /// Where its source code is.
    pub repository: Option<String>,
}

impl From<Server> for Found {
    fn from(server: Server) -> Self {
        Self { server, website: None, publisher: None, repository: None }
    }
}

#[derive(Deserialize)]
struct Known {
    name: String,
    about: String,
    address: String,
    website: String,
    /// Where somebody registers the hub, for a service that only lets in what somebody has registered.
    #[serde(default)]
    register: Option<Register>,
}

#[derive(Deserialize)]
struct Register {
    page: String,
    /// What this page calls the address to go back to, to fill it in.
    go_back_to: String,
}

static KNOWN: LazyLock<Vec<Known>> =
    LazyLock::new(|| serde_json::from_str(include_str!("known.json")).expect("a test reads this file"));

/// The well-known servers that have this in their name. All of them for an empty text.
pub fn known(text: &str) -> Vec<Found> {
    let text = text.trim().to_lowercase();
    let is_wanted = |known: &&Known| known.name.to_lowercase().contains(&text) || is_word_of(&text, &known.about);
    let found = KNOWN.iter().filter(is_wanted).filter_map(|known| {
        let mut server = servers::read(&known.address).pop()?;
        server.name.clone_from(&known.name);
        server.about = Some(known.about.clone());
        Some(Found {
            server,
            website: Some(known.website.clone()),
            publisher: owner_of(&known.website),
            repository: None,
        })
    });
    found.collect()
}

/// The page where somebody registers the hub to use the server at this address.
pub fn where_to_register(address: &str, go_back_to: &str) -> Option<String> {
    let is_there = |known: &&Known| known.address.trim_end_matches('/') == address.trim_end_matches('/');
    let register = KNOWN.iter().find(is_there)?.register.as_ref()?;
    let mut page = Url::parse(&register.page).ok()?;
    page.query_pairs_mut().append_pair(&register.go_back_to, go_back_to);
    Some(page.into())
}

fn is_word_of(word: &str, text: &str) -> bool {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|one| one == word)
}

/// Whether somebody may search for this, instead of having pasted something.
pub fn is_a_name(text: &str) -> bool {
    let text = text.trim();
    (2..=LONGEST).contains(&text.chars().count())
        && text.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '&' | '\''))
}

/// The name of a repository that somebody has pasted the link of. The page of a repository is never a server itself, but
/// the one that is made from it may be in the registry.
pub fn repository(text: &str) -> Option<(String, String)> {
    let url = Url::parse(text.trim()).ok()?;
    let host = url.host_str()?.trim_start_matches("www.");
    let mut parts = url.path_segments()?.filter(|part| !part.is_empty());
    let (owner, name) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
    SHELVES.contains(&host).then(|| (name.to_owned(), format!("https://{host}/{owner}/{name}").to_lowercase()))
}

/// Those in the registry that have a web address, the ones of the service with this name first.
pub async fn published(registry: &str, text: &str, reach: &Reach) -> Result<Vec<Found>, String> {
    let mut url = Url::parse(registry).and_then(|url| url.join("/v0.1/servers")).map_err(|error| error.to_string())?;
    url.query_pairs_mut()
        .append_pair("search", text.trim())
        .append_pair("version", "latest")
        .append_pair("limit", &MOST_ASKED.to_string());
    let read = async {
        let answer = reach.client.get(url).timeout(PATIENCE).send().await?.error_for_status()?;
        anyhow::Ok(serde_json::from_slice::<Value>(&hub_internet::read(answer, MOST_ANSWER).await?)?)
    };
    let list = read.await.map_err(|error| error.to_string())?;
    let word: String = text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let all = list["servers"].as_array().into_iter().flatten();
    let mut found: Vec<_> = all.filter_map(|one| read_one(&one["server"], &word)).collect();
    found.sort_by_key(|(rank, _)| Reverse(*rank));
    found.truncate(MOST_FOUND);
    Ok(found.into_iter().map(|(_, found)| found).collect())
}

/// How well it fits comes first, see [`published`].
fn read_one(listed: &Value, word: &str) -> Option<(u8, Found)> {
    let (space, name) = listed["name"].as_str()?.split_once('/')?;
    // The newest way to connect comes first in the list, and the hub knows all of them.
    let is_reachable = |server: &Server| matches!(server.way, Way::Address { .. });
    let mut server = servers::read(&listed.to_string()).into_iter().find(is_reachable)?;
    let service = space.rsplit('.').next().unwrap_or(space);
    let title = listed["title"].as_str().filter(|title| !title.trim().is_empty());
    server.name = match title {
        Some(title) => title.to_owned(),
        // Many services call theirs only what it is.
        None if ["mcp", "mcp-server", "server"].contains(&name) => crate::words(service),
        None => crate::words(name),
    };
    let publisher = match space.strip_prefix("io.github.") {
        Some(account) => format!("{account} on GitHub"),
        None => space.split('.').rev().collect::<Vec<_>>().join("."),
    };
    let plain = |text: &str| text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let owner = owner_of(&format!("https://{publisher}")).unwrap_or_default();
    let Way::Address { url, .. } = &server.way else { return None };
    let is_of_service = owner.split('.').next().is_some_and(|owner| plain(owner) == word);
    let is_at_home_there = owner_of(url).is_some_and(|there| there == owner);
    let rank = 4 * u8::from(is_of_service) + 2 * u8::from(plain(&server.name) == word) + u8::from(is_at_home_there);
    let repository = listed["repository"]["url"].as_str();
    let website = listed["websiteUrl"].as_str().or(repository);
    let website = website.filter(|website| website.starts_with("https://")).map(str::to_owned);
    let repository = repository.map(|link| link.trim_end_matches(['/']).trim_end_matches(".git").to_lowercase());
    Some((rank, Found { server, website, publisher: Some(publisher), repository }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_known_server_can_be_added() {
        let all = known("");
        assert_eq!(all.len(), KNOWN.len());
        for found in &all {
            let Way::Address { url, .. } = &found.server.way else { panic!("{}", found.server.name) };
            assert!(url.starts_with("https://") && found.server.blanks.is_empty(), "{url}");
            assert!(found.publisher.is_some());
        }
        let names = |text: &str| known(text).into_iter().map(|found| found.server.name).collect::<Vec<_>>();
        assert_eq!(names("notion"), ["Notion"]);
        assert_eq!(names("tasks"), ["Todoist", "monday.com"]);
    }

    #[test]
    fn the_server_of_the_service_itself_comes_first() {
        let listed = |name: &str, url: &str| {
            let remotes = json!([{ "type": "streamable-http", "url": url }]);
            json!({ "name": name, "description": "Notes", "version": "1.0.0", "remotes": remotes })
        };
        let rank = |name: &str, url: &str| read_one(&listed(name, url), "notion").unwrap();
        let (own, found) = rank("com.notion/mcp", "https://mcp.notion.com/mcp");
        assert_eq!(found.publisher.as_deref(), Some("notion.com"));
        let (other, found) = rank("io.github.somebody/notion", "https://gateway.example.com/notion/mcp");
        assert_eq!((&*found.server.name, found.publisher.as_deref()), ("Notion", Some("somebody on GitHub")));
        assert!(own > other);
        let program = json!({ "name": "com.example/notion", "packages": [{
            "registryType": "npm", "identifier": "notion-mcp", "transport": { "type": "stdio" },
        }] });
        assert!(read_one(&program, "notion").is_none(), "it has no address");
    }

    #[test]
    fn a_service_that_wants_a_registration_says_where() {
        let back = "http://127.0.0.1:47653/callback";
        let page = Url::parse(&where_to_register("https://api.githubcopilot.com/mcp", back).unwrap()).unwrap();
        assert_eq!((page.host_str(), page.path()), (Some("github.com"), "/settings/applications/new"));
        assert!(page.query_pairs().any(|(name, value)| name == "oauth_application[callback_url]" && value == back));
        assert_eq!(where_to_register("https://mcp.notion.com/mcp", back), None);
    }

    #[test]
    fn a_name_is_not_something_pasted() {
        assert!(is_a_name("Notion") && is_a_name("Home Assistant"));
        for pasted in ["", "x", "https://example.com/mcp", "npx -y @example/server --port 1", "{\"mcpServers\": {}}"] {
            assert!(!is_a_name(pasted), "{pasted}");
        }
    }
}
