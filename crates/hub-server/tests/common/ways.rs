//! Every way into the hub, read from its code, so that a new one is not forgotten.

use std::{collections::BTreeSet, fs, path::Path};

/// These answer in tests, or come from somewhere else. So does everything that begins with `hub-pretend-`.
const NOT_THE_HUB: &[&str] = &["hub-eval", "hub-release", "hub-test-home"];

/// Something that the hub answers, such as `GET /files/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Way {
    pub path: String,
    pub method: &'static str,
}

impl Way {
    /// The parts of the path that say which thing it is about, such as `id`.
    pub fn blanks(&self) -> Vec<&str> {
        self.path.split('/').filter_map(|part| part.strip_prefix('{')?.strip_suffix('}')).collect()
    }

    /// The path with something in each of the blanks.
    pub fn filled(&self, with: &[&str]) -> String {
        let mut with = with.iter();
        let parts = self.path.split('/').map(|part| match part.starts_with('{') {
            true => *with.next().expect("something for every blank"),
            false => part,
        });
        parts.collect::<Vec<_>>().join("/")
    }

    /// Ways about the same kind of thing have the same, such as `files` or `ai/projects`.
    pub fn area(&self) -> String {
        let parts: Vec<_> = self.path.split('/').skip(1).take_while(|part| !part.starts_with('{')).collect();
        let deep = if matches!(parts.first(), Some(&"ai" | &"mail" | &"calendar" | &"wiki")) { 2 } else { 1 };
        parts.into_iter().take(deep).collect::<Vec<_>>().join("/")
    }
}

/// What people and their apps can ask. Some of these are only for other homes, and the hub does not know them here.
pub fn ways() -> Vec<Way> {
    ways_in(|_| true)
}

/// What other homes can ask, and what people can that is written next to it.
pub fn ways_for_homes() -> Vec<Way> {
    ways_in(|source| source.contains("FromHome"))
}

fn ways_in(is_part: impl Fn(&str) -> bool) -> Vec<Way> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources = Vec::new();
    for part in fs::read_dir(crates).unwrap().flatten() {
        let name = part.file_name();
        let name = name.to_string_lossy();
        if !NOT_THE_HUB.contains(&&*name) && !name.starts_with("hub-pretend-") {
            read(&part.path().join("src"), &mut sources);
        }
    }
    // Comments and hearts have the same routes in several places: `hub_talk::router::<Posts, RouterState>("/posts")`.
    let talked_about: Vec<&str> = sources
        .iter()
        .flat_map(|source| source.split("hub_talk::router::<").skip(1))
        .filter_map(|rest| rest.split_once(">(\"")?.1.split_once('"'))
        .map(|(things, _)| things)
        .collect();
    let mut ways = BTreeSet::new();
    for source in sources.iter().filter(|source| is_part(source)) {
        // Such as `.nest("/ai", routes)`, in the same file.
        // Code that reads code has some of this in it as well.
        let within = source.split(".nest(\"").skip(1).filter_map(|rest| Some(rest.split_once('"')?.0));
        let within = within.filter(|within| within.starts_with('/') && *within != "/v1").last().unwrap_or_default();
        for rest in source.split(".route(").skip(1) {
            let Some((path, rest)) = rest.trim_start_matches(|it: char| it != '"' && it != ')')[..]
                .strip_prefix('"')
                .and_then(|rest| rest.split_once('"'))
            else {
                continue;
            };
            let path = path.replace("{{", "{").replace("}}", "}");
            if !path.starts_with(['/', '{']) {
                continue;
            }
            let handlers = until_closed(rest);
            let methods =
                [("GET", "get("), ("POST", "post("), ("PUT", "put("), ("PATCH", "patch("), ("DELETE", "delete(")];
            for (method, call) in methods {
                let is_there = handlers
                    .match_indices(call)
                    .any(|(at, _)| !handlers[..at].ends_with(|before: char| before.is_alphanumeric() || before == '_'));
                if !is_there {
                    continue;
                }
                match path.strip_prefix("{things}") {
                    Some(rest) => {
                        ways.extend(talked_about.iter().map(|it| Way { path: format!("{it}{rest}"), method }))
                    }
                    None => _ = ways.insert(Way { path: format!("{within}{path}"), method }),
                }
            }
        }
    }
    ways.into_iter().collect()
}

fn read(folder: &Path, into: &mut Vec<String>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        match entry.path() {
            path if path.is_dir() => read(&path, into),
            path => into.push(fs::read_to_string(path).unwrap_or_default()),
        }
    }
}

/// Up to the bracket that closes one that is open.
fn until_closed(text: &str) -> &str {
    let mut open = 1;
    let end = text.find(|it: char| {
        open += i32::from(it == '(') - i32::from(it == ')');
        open == 0
    });
    &text[..end.unwrap_or(text.len())]
}
