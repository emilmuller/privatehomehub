//! A line that somebody would type into a terminal to add or to start a server.

use std::collections::BTreeMap;

use super::{Client, Server, Way, json, link, list, name_of_package, one};

/// Programs that start other programs, or run what somebody wrote. A line with one of these can only be a server here.
const STARTERS: [&str; 15] = [
    "npx", "bunx", "pnpx", "pnpm", "bun", "node", "deno", "uvx", "uv", "pipx", "python", "python3", "docker", "podman",
    "dnx",
];

pub fn read(text: &str) -> Option<Server> {
    // A backslash at the end of a line means that it goes on, and PowerShell has another sign for that.
    let text = text.trim().trim_start_matches("$ ").replace("\\\n", " ").replace("\\\r\n", " ").replace("`\n", " ");
    if text.contains('\n') {
        return None;
    }
    let mut parts = shlex::split(&text)?;
    let mut env = BTreeMap::new();
    while let Some((name, value)) = parts.first().and_then(|part| pair(part)) {
        env.insert(name.to_owned(), value.to_owned());
        parts.remove(0);
    }
    let program = parts.first()?.to_lowercase();
    let program = program.rsplit(['/', '\\']).next()?.trim_end_matches(".exe").to_owned();
    if let Some(at) = parts.iter().position(|part| part == "--add-mcp") {
        let value = json(parts.get(at + 1)?)?;
        return list(&value).into_iter().next();
    }
    if parts.get(1).is_some_and(|word| word == "mcp") && !STARTERS.contains(&program.as_str()) {
        return added(&parts[2..]);
    }
    let is_shell = matches!(program.as_str(), "cmd" | "cmd.cmd");
    if !is_shell && !STARTERS.contains(&program.as_str()) {
        return None;
    }
    let command = parts.remove(0);
    if parts.is_empty() {
        return None;
    }
    let (command, args) = without_shell(&command, parts);
    let mut server = Server::program(&name_for(&command, &args), &command, args);
    if let Way::Program { env: all, .. } = &mut server.way {
        all.append(&mut env);
    }
    Some(server)
}

fn pair(text: &str) -> Option<(&str, &str)> {
    let (name, value) = text.split_once('=')?;
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    is_name.then_some((name, value))
}

/// Windows needs its shell to start `npx`. The hub starts it the way the system there wants it.
pub fn without_shell(command: &str, mut args: Vec<String>) -> (String, Vec<String>) {
    let is_shell = matches!(command.to_lowercase().as_str(), "cmd" | "cmd.exe");
    if is_shell && args.len() > 1 && args[0].eq_ignore_ascii_case("/c") {
        args.remove(0);
        let command = args.remove(0);
        return (command, args);
    }
    (command.to_owned(), args)
}

/// `claude mcp add`, and the same in Codex, Copilot and Gemini. `words` is what comes after `mcp`.
fn added(words: &[String]) -> Option<Server> {
    let (first, words) = words.split_first()?;
    if first == "add-json" {
        let words: Vec<_> = without_scope(words);
        let value = json(words.get(1)?)?;
        return one(words[0], value.as_object()?, &value);
    }
    if first != "add" {
        return None;
    }
    let (mut env, mut headers) = (BTreeMap::new(), BTreeMap::new());
    let (mut client, mut secret, mut kind, mut url) = (None, None, String::new(), None);
    let mut rest: Vec<String> = Vec::new();
    let mut words = words.iter().map(String::as_str).peekable();
    while let Some(word) = words.next() {
        if word == "--" {
            rest.extend(words.by_ref().map(str::to_owned));
            break;
        }
        // Once the command of the server has begun, everything belongs to that.
        if rest.len() > 1 || !word.starts_with('-') {
            rest.push(word.to_owned());
            continue;
        }
        let (option, mut value) = match word.split_once('=') {
            Some((option, value)) if option.starts_with("--") => (option, Some(value)),
            _ => (word, None),
        };
        let mut next = || value.take().or_else(|| words.next());
        match option {
            "-e" | "--env" => {
                let (name, value) = pair(next()?)?;
                env.insert(name.to_owned(), value.to_owned());
                // Several may follow, up to the name of the server.
                while let Some((name, value)) = words.peek().and_then(|word| pair(word)) {
                    env.insert(name.to_owned(), value.to_owned());
                    words.next();
                }
            }
            "-H" | "--header" => {
                let (name, value) = next()?.split_once(':')?;
                headers.insert(name.trim().to_owned(), value.trim().to_owned());
            }
            "-t" | "--transport" | "--type" => kind = next()?.to_lowercase(),
            "--url" => url = next().map(str::to_owned),
            "--bearer-token-env-var" => {
                headers.insert("Authorization".into(), format!("Bearer ${{{}}}", next()?));
            }
            "--client-id" => client = next().map(str::to_owned),
            // Claude Code asks for the secret itself.
            "--client-secret" => secret = Some("${client_secret}".to_owned()),
            "-s" | "--scope" | "--callback-port" | "--description" | "--timeout" => drop(next()),
            _ => {}
        }
    }
    if rest.is_empty() {
        return None;
    }
    let name = rest.remove(0);
    let is_address = |text: &String| text.starts_with("http://") || text.starts_with("https://");
    let url = url.or_else(|| rest.first().filter(|text| is_address(text)).cloned());
    if let Some(url) = url {
        let mut server = link(&url)?;
        server.name = name;
        if let Way::Address { headers: all, client: known, is_old, .. } = &mut server.way {
            *all = headers;
            *known = client.map(|id| Client { id, secret });
            *is_old |= kind == "sse";
        }
        return Some(server);
    }
    // The command may have come as one text.
    if let [whole] = &rest[..]
        && whole.contains(' ')
    {
        rest = shlex::split(whole)?;
    }
    if rest.is_empty() {
        return None;
    }
    let command = rest.remove(0);
    let mut server = Server::program(&name, &command, rest);
    if let Way::Program { env: all, .. } = &mut server.way {
        *all = env;
    }
    Some(server)
}

fn without_scope(words: &[String]) -> Vec<&str> {
    let mut words = words.iter().map(String::as_str);
    let mut all = Vec::new();
    while let Some(word) = words.next() {
        match word {
            "-s" | "--scope" => drop(words.next()),
            word if word.starts_with("--") => {}
            word => all.push(word),
        }
    }
    all
}

/// What to call a server that nobody gave a name.
pub fn name_for(command: &str, args: &[String]) -> String {
    let program = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let program = program.trim_end_matches(".exe").trim_end_matches(".cmd");
    if !STARTERS.contains(&program) {
        return name_of_package(command);
    }
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            // These say which package it is.
            "--package" | "-p" | "--from" if program != "docker" => {
                if let Some(package) = args.next() {
                    return name_of_package(package);
                }
            }
            "-e" | "--env" | "-v" | "--volume" | "--mount" | "--name" | "--network" | "-p" | "--with" | "--python"
            | "--directory" | "--env-file" => drop(args.next()),
            "run" | "x" | "exec" | "dlx" | "tool" | "-m" => {}
            arg if arg.starts_with('-') => {}
            package => return name_of_package(package),
        }
    }
    name_of_package(command)
}
