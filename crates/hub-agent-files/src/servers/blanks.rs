//! What a person has to fill in before a server works.
//!
//! Some formats have a list of it. Most examples only have a word such as `<YOUR_TOKEN>` where it belongs, and those are
//! found by the way they look.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Server, Way};

/// Something to fill in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blank {
    /// Stands for it in the texts of the server, as `${name}`.
    pub name: String,
    /// For people, such as `API key`.
    pub label: String,
    pub about: Option<String>,
    pub kind: Kind,
    pub default: Option<String>,
    pub choices: Vec<String>,
    pub is_needed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    /// Nobody else should see it, not even on the screen.
    Secret,
    /// A file or a folder on the computer where the server runs.
    Place,
}

impl Blank {
    pub fn new(name: &str, kind: Kind) -> Self {
        let (name, label) = (name.to_owned(), label(name));
        Self { name, label, about: None, kind, default: None, choices: Vec::new(), is_needed: true }
    }
}

/// What the program that starts a server knows without asking somebody.
const KNOWN: [&str; 16] = [
    "workspaceFolder",
    "workspaceFolderBasename",
    "workspaceRoot",
    "userHome",
    "HOME",
    "USERPROFILE",
    "pathSeparator",
    "/",
    "__dirname",
    "DESKTOP",
    "DOCUMENTS",
    "DOWNLOADS",
    "PLUGIN_ROOT",
    "PLUGIN_DATA",
    "CLAUDE_PLUGIN_ROOT",
    "CLAUDE_PROJECT_DIR",
];

/// Whether something with this name should not be shown.
pub fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    let parts: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    ["token", "secret", "password", "passwd", "apikey", "credential", "authorization", "cookie"]
        .iter()
        .any(|word| name.contains(word))
        || parts.iter().any(|part| matches!(*part, "key" | "pat" | "auth" | "pwd" | "bearer"))
}

/// `API key` for `NOTION_API_KEY`, because everybody knows which server this is about.
fn label(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut before = ' ';
    for c in name.chars() {
        if !c.is_alphanumeric() {
            words.push(String::new());
        } else if words.is_empty() || (c.is_uppercase() && before.is_lowercase()) {
            words.push(c.to_lowercase().collect());
        } else if let Some(word) = words.last_mut() {
            word.extend(c.to_lowercase());
        }
        before = c;
    }
    words.retain(|word| !word.is_empty() && word != "your");
    let text = words.join(" ");
    let short =
        ["api key", "access token", "api token", "client id", "client secret", "secret key", "token", "password"];
    let text = short.into_iter().find(|end| text.ends_with(end)).map_or(text.clone(), str::to_owned);
    let text = text.replace("api ", "API ").replace("url", "URL").replace(" id", " ID");
    if text.starts_with("API") || text.starts_with("URL") { text } else { super::capital(&text) }
}

/// Goes through the `${…}` of a text. What `answer` says stands there instead.
pub fn fill(text: &str, mut answer: impl FnMut(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(end) = rest[start..].find('}').map(|end| start + end) else { break };
        out.push_str(&rest[..start]);
        out.push_str(&answer(&rest[start + 2..end]));
        rest = &rest[end + 1..];
    }
    out + rest
}

/// Finds everything that is to fill in, and writes all of it in the same way.
pub fn find(server: &mut Server) {
    let mut blanks = std::mem::take(&mut server.blanks);
    let is_program = matches!(server.way, Way::Program { .. });
    let mut used = Vec::new();
    for (field, text) in server.texts() {
        let mut add = |name: &str, kind: Kind, default: Option<&str>| {
            // Whoever wrote the example often did not say it, but a word such as TOKEN tells enough.
            let kind = if kind == Kind::Text && (is_secret(name) || field.is_some_and(is_secret)) {
                Kind::Secret
            } else {
                kind
            };
            used.push(name.to_owned());
            if let Some(known) = blanks.iter_mut().find(|blank| blank.name == name) {
                known.default = known.default.take().or(default.map(str::to_owned));
                return;
            }
            let is_needed = default.is_none_or(|default| !default.is_empty());
            let default = default.filter(|default| !default.is_empty()).map(str::to_owned);
            blanks.push(Blank { default, is_needed, ..Blank::new(name, kind) });
        };
        *text = fill(text, |inner| {
            let inner = inner.strip_prefix("input:").or(inner.strip_prefix("env:")).unwrap_or(inner);
            let inner = inner.strip_prefix("user_config.").unwrap_or(inner);
            let (name, default) = match inner.split_once(":-") {
                Some((name, default)) => (name, Some(default)),
                None => (inner, None),
            };
            if !KNOWN.contains(&name) {
                add(name, Kind::Text, default);
            }
            format!("${{{name}}}")
        });
        if let Some(looks) = example(text, field, is_program) {
            add(&looks.name, looks.kind, None);
            text.replace_range(looks.range, &format!("${{{}}}", looks.name));
        }
    }
    blanks.retain(|blank| used.contains(&blank.name));
    server.blanks = blanks;
}

struct Example {
    range: std::ops::Range<usize>,
    name: String,
    kind: Kind,
}

/// A word that only stands for something, such as `<YOUR_TOKEN>`, `your-api-key` or `/path/to/files`.
fn example(text: &str, field: Option<&str>, is_program: bool) -> Option<Example> {
    if text.contains("${") {
        return None;
    }
    // `Bearer TOKEN`, `--key=KEY`, `?key=KEY`
    let start = text.rfind([' ', '=', '&']).map_or(0, |at| at + 1);
    let word = &text[start..];
    let lower = word.to_lowercase();
    let named = |word: &str| match field {
        Some(field) => field.to_owned(),
        None => {
            let name = word.replace(|c: char| !c.is_alphanumeric(), "_");
            let before = text[..start].trim_end_matches(['=', ' ', '&']);
            let before = before.rsplit(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_'))).next();
            let name = before.filter(|before| start > 0 && !before.is_empty()).map_or(name, str::to_owned);
            name.trim_matches(['_', '-']).to_owned()
        }
    };
    if is_program && field.is_none_or(|field| !is_secret(field)) {
        let is_place =
            ["/path/to", "c:\\path\\to", "/users/username", "/users/your", "/home/user/", "c:\\users\\username"];
        if is_place.iter().any(|begin| lower.starts_with(begin)) {
            let name = field.map_or_else(|| "folder".to_owned(), str::to_owned);
            return Some(Example { range: start..text.len(), name, kind: Kind::Place });
        }
    }
    let inner = word.strip_prefix(['<', '[', '{']).and_then(|word| word.strip_suffix(['>', ']', '}']));
    let is_in_brackets = inner.is_some_and(|inner| {
        !inner.is_empty() && inner.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.'))
    });
    let secret = field.is_some_and(is_secret);
    let is_made_up = lower.starts_with("your")
        || lower.contains("_your_")
        || lower.contains("-your-")
        || lower.contains("your_")
        || lower.contains("your-")
        || ["changeme", "change-me", "change_me", "replace_me", "replace-me", "insert_", "xxx"]
            .iter()
            .any(|one| lower.starts_with(one))
        || (secret && (word.is_empty() || lower.ends_with("...") || lower.ends_with("…") || lower.ends_with("xxxx")));
    if !(is_in_brackets || is_made_up) || (field.is_none() && word.is_empty()) {
        return None;
    }
    let name = named(inner.unwrap_or(word));
    let kind = if is_secret(&name) || secret { Kind::Secret } else { Kind::Text };
    (!name.is_empty()).then_some(Example { range: start..text.len(), name, kind })
}

/// VS Code has a list of what it asks for.
pub fn of_vs_code(whole: &Value) -> Vec<Blank> {
    let whole = whole.get("mcp").filter(|inner| inner.get("inputs").is_some()).unwrap_or(whole);
    let inputs = whole.get("inputs").and_then(Value::as_array).into_iter().flatten();
    let read = |input: &Value| {
        let text =
            |key: &str| input.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned);
        let name = text("id")?;
        let is_password = input.get("password") == Some(&true.into()) || is_secret(&name);
        let kind = if is_password { Kind::Secret } else { Kind::Text };
        let choices = input.get("options").and_then(Value::as_array).into_iter().flatten();
        let choices = choices.filter_map(|one| one.as_str().or_else(|| one.get("value")?.as_str()).map(str::to_owned));
        let choices = choices.collect();
        let about = text("description");
        Some(Blank { about, default: text("default"), choices, ..Blank::new(&name, kind) })
    };
    inputs.filter_map(read).collect()
}
