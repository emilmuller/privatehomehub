//! Lists of MCP servers, and everything else that people paste to say which one they mean.
//!
//! Each program has its own format for the same few facts: an address, or a program with what it is given. People find them
//! in the instructions of a server, made for some other program, so all of these are read:
//!
//! - an address
//! - `mcpServers` and its relatives, as JSON with comments or as the TOML of Codex, also a part cut out of one
//! - a command, such as `claude mcp add` or `npx`
//! - a link that installs a server in Cursor or VS Code
//! - an entry of the registry of MCP servers (`server.json`), and the description in a bundle (`manifest.json`)
//! - a text around one of these
//!
//! What a person has to fill in is a [`Blank`], however the format writes it. In the texts of a [`Server`] it is `${name}`.

mod blanks;
mod command;
mod registry;

use std::collections::{BTreeMap, HashSet};

use data_encoding::{BASE64_NOPAD, BASE64URL_NOPAD};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::front;

pub use blanks::{Blank, Kind, is_secret};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    /// The way the list calls it. It may be a guess.
    pub name: String,
    pub about: Option<String>,
    pub way: Way,
    /// What to fill in before it works.
    pub blanks: Vec<Blank>,
    /// Only these of its tools are wanted. `None` for all of them.
    pub tools: Option<Vec<String>>,
    /// It is in the list, but not in use.
    pub is_off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Way {
    Address {
        url: String,
        /// The list says that it speaks the first way over HTTP, with one connection for each direction.
        is_old: bool,
        headers: BTreeMap<String, String>,
        /// What the program is called at the service where people sign in, if it was made known there.
        client: Option<Client>,
        /// What to ask for when somebody signs in.
        scopes: Vec<String>,
    },
    Program {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        folder: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    pub id: String,
    pub secret: Option<String>,
}

impl Server {
    fn new(name: impl Into<String>, way: Way) -> Self {
        let (name, blanks) = (name.into(), Vec::new());
        Self { name, about: None, way, blanks, tools: None, is_off: false }
    }

    fn at(name: &str, url: &str, is_old: bool) -> Self {
        let (url, headers, client, scopes) = (url.trim().to_owned(), BTreeMap::new(), None, Vec::new());
        Self::new(name, Way::Address { url, is_old, headers, client, scopes })
    }

    fn program(name: &str, command: &str, args: Vec<String>) -> Self {
        let (command, args) = command::without_shell(command, args);
        Self::new(name, Way::Program { command, args, env: BTreeMap::new(), folder: None })
    }

    /// Everything in it that can have a blank.
    fn texts(&mut self) -> Vec<(Option<&str>, &mut String)> {
        match &mut self.way {
            Way::Address { url, headers, client, .. } => {
                let mut all = vec![(None, url)];
                all.extend(headers.iter_mut().map(|(name, value)| (Some(name.as_str()), value)));
                if let Some(client) = client {
                    all.push((Some("client_id"), &mut client.id));
                    all.extend(client.secret.as_mut().map(|secret| (Some("client_secret"), secret)));
                }
                all
            }
            Way::Program { command, args, env, folder } => {
                let mut all = vec![(None, command)];
                all.extend(args.iter_mut().map(|arg| (None, arg)));
                all.extend(env.iter_mut().map(|(name, value)| (Some(name.as_str()), value)));
                all.extend(folder.as_mut().map(|folder| (None, folder)));
                all
            }
        }
    }

    /// Makes a blank of every key that somebody left in the text, and returns the keys. So whoever sees the server does not
    /// see them, and each person can have their own.
    pub fn take_secrets(&mut self) -> BTreeMap<String, String> {
        let mut taken = BTreeMap::new();
        for (field, text) in self.texts() {
            let Some(field) = field.filter(|field| is_secret(field) && !text.is_empty() && !text.contains("${")) else {
                continue;
            };
            // `Bearer …` says what kind of key it is, and is none itself.
            let start = text.split_once(' ').map_or(0, |(kind, _)| kind.len() + 1);
            taken.insert(field.to_owned(), text.split_off(start));
            text.push_str(&format!("${{{field}}}"));
        }
        for name in taken.keys() {
            self.blanks.push(Blank::new(name, Kind::Secret));
        }
        taken
    }

    /// Fills in what a person or their computer says. The names of what is still missing, if something is.
    pub fn filled(mut self, answers: &BTreeMap<String, String>) -> Result<Self, Vec<String>> {
        let mut missing = Vec::new();
        let defaults: BTreeMap<_, _> =
            self.blanks.iter().filter_map(|blank| Some((blank.name.clone(), blank.default.clone()?))).collect();
        let optional: HashSet<_> =
            self.blanks.iter().filter(|blank| !blank.is_needed).map(|blank| blank.name.clone()).collect();
        let mut without = HashSet::new();
        for (field, text) in self.texts() {
            *text = blanks::fill(text, |name| {
                let answer = answers.get(name).filter(|answer| !answer.is_empty()).or_else(|| defaults.get(name));
                if answer.is_none() && optional.contains(name) {
                    without.extend(field.map(str::to_owned));
                } else if answer.is_none() && !missing.iter().any(|one| one == name) {
                    missing.push(name.to_owned());
                }
                answer.cloned().unwrap_or_default()
            });
        }
        // Something that nobody has to say is better left out than empty.
        match &mut self.way {
            Way::Address { headers, .. } => headers.retain(|name, _| !without.contains(name)),
            Way::Program { env, .. } => env.retain(|name, _| !without.contains(name)),
        }
        if missing.is_empty() { Ok(self) } else { Err(missing) }
    }
}

/// The servers that a text is about. Nothing if it is about none.
pub fn read(text: &str) -> Vec<Server> {
    let text = text.trim().trim_start_matches('\u{feff}');
    let whole = exactly(text);
    let mut all = if whole.is_empty() { within(text) } else { whole };
    for server in &mut all {
        blanks::find(server);
    }
    all
}

/// A text that is nothing but the description of servers.
fn exactly(text: &str) -> Vec<Server> {
    if text.is_empty() {
        return Vec::new();
    }
    if !text.contains(char::is_whitespace) && text.contains(':') && !text.starts_with(['{', '"', '[']) {
        return link(text).into_iter().collect();
    }
    if let Some(value) = json(text) {
        return list(&value);
    }
    if text.contains("mcp_servers")
        && let Ok(value) = toml::from_str::<Value>(text)
    {
        return list(&value);
    }
    command::read(text).into_iter().collect()
}

/// The first description in a text for people, such as a page about a server.
fn within(text: &str) -> Vec<Server> {
    let mut code: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            open = !open;
            if open {
                code.push(String::new());
            }
        } else if let (true, Some(block)) = (open, code.last_mut()) {
            *block += line;
            block.push('\n');
        }
    }
    // A line of its own, or between backticks in a sentence.
    let parts = code.iter().flat_map(|block| block.lines()).chain(text.lines().flat_map(|line| line.split('`')));
    let parts = parts.map(|line| line.trim().trim_start_matches(['$', '>', ' ']));
    let lines: Vec<&str> = parts.collect();
    let blocks = code.iter().map(|block| block.trim());
    if let Some(all) = blocks.map(exactly).find(|all| !all.is_empty()) {
        return all;
    }
    // Braces in the middle of a sentence.
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}'))
        && start < end
        && let Some(value) = json(&text[start..=end])
    {
        let all = list(&value);
        if !all.is_empty() {
            return all;
        }
    }
    if let Some(server) = lines.iter().find_map(|line| command::read(line)) {
        return vec![server];
    }
    let words = lines.iter().flat_map(|line| line.split_whitespace());
    let words = words.map(|word| word.trim_matches(['(', ')', '<', '>', '"', '\'', '`', ',', '.', '[', ']']));
    let all: Vec<&str> = words.filter(|word| word.starts_with("https://") || word.starts_with("http://")).collect();
    // A page has many addresses, and most of them are pages as well.
    let is_likely = |url: &&&str| {
        Url::parse(url).is_ok_and(|url| {
            let host = url.host_str().unwrap_or_default();
            host.starts_with("mcp.") || url.path().split('/').any(|part| matches!(part, "mcp" | "sse"))
        })
    };
    let meant = all.iter().find(is_likely).or(all.first().filter(|_| all.len() == 1));
    meant.and_then(|url| link(url)).into_iter().collect()
}

fn json(text: &str) -> Option<Value> {
    let parse = |text: &str| json5::from_str::<Value>(text).ok().filter(|value| value.is_object() || value.is_array());
    // Cut out of the middle of a list: `"github": { … }`, often with a comma behind it.
    parse(text).or_else(|| {
        let text = text.trim().trim_end_matches(',');
        let is_cut_out = text.starts_with(['"', '\''])
            || text.split_once(':').is_some_and(|(name, rest)| {
                !name.trim().is_empty() && !name.contains(char::is_whitespace) && rest.trim_start().starts_with('{')
            });
        is_cut_out.then(|| parse(&format!("{{{text}}}")))?
    })
}

/// An address, or a link that installs something.
fn link(text: &str) -> Option<Server> {
    let url = Url::parse(text).ok()?;
    let asked: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
    let named = asked.get("name").map(String::as_str);
    // `vscode:mcp/install?{…}`
    if matches!(url.scheme(), "vscode" | "vscode-insiders") && url.path().trim_matches('/') == "mcp/install" {
        let value = json(&percent_decode_str(url.query()?).decode_utf8().ok()?)?;
        return one(value.get("name").and_then(Value::as_str).unwrap_or_default(), value.as_object()?, &value);
    }
    if let Some(config) = asked.get("config").filter(|_| url.path().contains("mcp") || url.scheme() == "cursor") {
        let value = json(config).or_else(|| {
            // A plus in it became a space on the way.
            let config = config.replace(' ', "+");
            let config = config.trim_end_matches('=').as_bytes();
            let bytes = BASE64_NOPAD.decode(config).or_else(|_| BASE64URL_NOPAD.decode(config)).ok()?;
            json(std::str::from_utf8(&bytes).ok()?)
        })?;
        // Some links have the whole list in them.
        return one(named.unwrap_or_default(), value.as_object()?, &value).or_else(|| list(&value).into_iter().next());
    }
    if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() {
        let is_old = url.path().trim_end_matches('/').ends_with("/sse");
        return Some(Server::at(&name_of_host(&url), text, is_old));
    }
    None
}

/// `Linear` for `https://mcp.linear.app/sse`.
fn name_of_host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    if url.domain().is_none() {
        return host.to_owned();
    }
    let parts: Vec<&str> = host.split('.').collect();
    let known = parts.len().saturating_sub(1).max(1);
    let name = parts[..known].iter().rev().find(|part| {
        !matches!(**part, "mcp" | "api" | "www" | "com" | "co" | "server" | "remote" | "app") || parts.len() < 3
    });
    capital(name.unwrap_or(&parts[0]))
}

/// `Filesystem` for `@modelcontextprotocol/server-filesystem@1.2`.
fn name_of_package(package: &str) -> String {
    let package = package.trim_end_matches(".git").trim_end_matches('/');
    let whole = package.rsplit(['/', '\\']).next().unwrap_or(package);
    let whole = whole.split(['@', ':', '=', '[']).find(|part| !part.is_empty()).unwrap_or(whole);
    let whole = [".js", ".py", ".ts", ".mjs", ".exe"].iter().fold(whole, |name, end| name.trim_end_matches(end));
    let words = whole.split(['-', '_', '.']).filter(|word| !matches!(*word, "" | "mcp" | "server" | "servers"));
    let name = words.collect::<Vec<_>>().join(" ");
    if !name.is_empty() {
        return capital(&name);
    }
    // `@playwright/mcp` only says who made it.
    let maker = package.rsplit_once('/').map(|(before, _)| before.trim_start_matches('@'));
    capital(maker.filter(|maker| !maker.is_empty()).unwrap_or(whole))
}

fn capital(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Every place where programs have their list.
const LISTS: [&str; 6] = ["mcpServers", "mcp_servers", "servers", "context_servers", "mcp", "mcp.servers"];

fn list(value: &Value) -> Vec<Server> {
    if let Value::Array(all) = value {
        return all.iter().flat_map(list).collect();
    }
    let Some(object) = value.as_object() else { return Vec::new() };
    if let Some(server) = registry::read(object) {
        return vec![server];
    }
    for key in LISTS {
        match object.get(key) {
            // `mcp` may be the list or have the list in it.
            Some(Value::Object(inner)) if key == "mcp" && inner.get("servers").is_some_and(Value::is_object) => {
                return list(&object[key]);
            }
            Some(Value::Object(all)) => {
                let all = all.iter().filter_map(|(name, server)| one(name, server.as_object()?, value));
                return all.collect();
            }
            Some(Value::Array(all)) => return all.iter().flat_map(list).collect(),
            _ => {}
        }
    }
    let named = |key: &str| object.get(key).and_then(Value::as_str);
    if let Some(server) = one(named("name").or(named("server_label")).unwrap_or_default(), object, value) {
        return vec![server];
    }
    // Only names with a server each, without anything around them.
    let inner = object.iter().map(|(name, server)| one(name, server.as_object()?, value));
    inner.collect::<Option<Vec<_>>>().unwrap_or_default()
}

fn words(value: Option<&Value>) -> Vec<String> {
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(on) => Some(on.to_string()),
        _ => None,
    };
    match value {
        Some(Value::Array(all)) => all.iter().filter_map(text).collect(),
        Some(one) => text(one).into_iter().collect(),
        None => Vec::new(),
    }
}

fn pairs(value: Option<&Value>) -> BTreeMap<String, String> {
    let all = value.and_then(Value::as_object).into_iter().flatten();
    all.filter_map(|(name, value)| Some((name.clone(), words(Some(value)).into_iter().next()?))).collect()
}

/// One entry of a list. `whole` is all of it, because VS Code says there what to ask for.
fn one(name: &str, entry: &Map<String, Value>, whole: &Value) -> Option<Server> {
    let text = |keys: &[&str]| keys.iter().find_map(|key| entry.get(*key)?.as_str()).filter(|text| !text.is_empty());
    let kind = text(&["type", "transport"]).unwrap_or_default().to_lowercase();
    // Gemini means the old way with `url`, but says so in no other place. A server that no longer speaks it is asked for the
    // new one anyway.
    let url = text(&["url", "serverUrl", "httpUrl", "server_url", "uri", "endpoint"]);
    let mut server = if let Some(url) = url {
        let parsed = Url::parse(url).ok();
        let guess = parsed.as_ref().map(name_of_host).unwrap_or_default();
        let is_old = kind == "sse" || parsed.is_some_and(|url| url.path().trim_end_matches('/').ends_with("/sse"));
        let mut server = Server::at(if name.is_empty() { &guess } else { name }, url, is_old);
        if let Way::Address { headers, client, scopes, .. } = &mut server.way {
            headers.extend(pairs(entry.get("headers")));
            headers.extend(pairs(entry.get("http_headers")));
            let from_env = pairs(entry.get("env_http_headers")).into_iter();
            headers.extend(from_env.map(|(name, variable)| (name, format!("${{{variable}}}"))));
            if let Some(variable) = text(&["bearer_token_env_var"]) {
                headers.insert("Authorization".into(), format!("Bearer ${{{variable}}}"));
            }
            if let Some(token) = text(&["authorization_token", "authorization", "bearerToken", "bearer_token"]) {
                let token = token.strip_prefix("Bearer ").unwrap_or(token);
                headers.insert("Authorization".into(), format!("Bearer {token}"));
            }
            let sign_in = entry.get("oauth").or(entry.get("auth")).and_then(Value::as_object);
            let find = |keys: [&str; 3]| {
                let all = [sign_in, Some(entry)].into_iter().flatten();
                all.flat_map(|from| keys.iter().filter_map(|key| from.get(*key)?.as_str())).next().map(str::to_owned)
            };
            if let Some(id) = find(["clientId", "client_id", "oauthClientId"]) {
                let secret = find(["clientSecret", "client_secret", "oauthClientSecret"]);
                *client = Some(Client { id, secret });
            }
            if let Some(sign_in) = sign_in {
                let named = if sign_in.contains_key("scopes") { "scopes" } else { "scope" };
                let all = front::list(sign_in, named).into_iter();
                *scopes = all.flat_map(|one| one.split_whitespace().map(str::to_owned).collect::<Vec<_>>()).collect();
            }
        }
        server
    } else {
        // Some have the command and what it is given in one list, some have an object there.
        let inner = entry.get("command").and_then(Value::as_object);
        let from = inner.unwrap_or(entry);
        let mut all = words(from.get("command").or_else(|| from.get("path"))).into_iter();
        let mut command = all.next().filter(|command| !command.trim().is_empty())?;
        let mut args: Vec<String> = all.chain(words(from.get("args"))).collect();
        // The whole line in one text.
        if args.is_empty()
            && command.contains(' ')
            && let Some(mut parts) = shlex::split(&command).filter(|parts| parts.len() > 1)
        {
            command = parts.remove(0);
            args = parts;
        }
        let name = if name.is_empty() { command::name_for(&command, &args) } else { name.to_owned() };
        let mut server = Server::program(&name, &command, args);
        if let Way::Program { env, folder, .. } = &mut server.way {
            env.extend(pairs(from.get("env")));
            env.extend(pairs(entry.get("environment")));
            *folder = text(&["cwd", "workingDirectory"]).map(str::to_owned);
        }
        server
    };
    server.about = text(&["description"]).map(str::to_owned);
    let tools = words(entry.get("tools").or(entry.get("enabled_tools")).or(entry.get("includeTools")));
    server.tools = (!tools.is_empty() && !tools.iter().any(|tool| tool == "*")).then_some(tools);
    server.is_off = entry.get("disabled") == Some(&true.into()) || entry.get("enabled") == Some(&false.into());
    server.blanks = blanks::of_vs_code(whole);
    Some(server)
}

#[cfg(test)]
mod tests;
