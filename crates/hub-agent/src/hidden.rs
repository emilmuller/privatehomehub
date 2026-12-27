//! Passwords and keys never show in what people see of the AI's work. They could stand in what a tool was given or in
//! what came back from one, for example in a page of the web.

use std::sync::LazyLock;

use hub_protocol::{
    access::Saved,
    ai::record::{Act, Did, Record, WebPage},
};
use regex_lite::{Captures, Regex};
use serde_json::Value;

const HIDDEN: &str = "(hidden)";

static NAMES: LazyLock<Regex> = LazyLock::new(|| {
    made(
        r"(?i)(passwor[dt]|passwd|passphrase|passcode|secret|api[-_ ]?key|private[-_ ]?key|authorization|cookie|(^|[-_a-z])token)$",
    )
});

static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    made(concat!(
        r#"(?i)((?:passwor[dt]|passwd|passphrase|passcode|secret|api[-_ ]?key|private[-_ ]?key|token)["']?\s*[:=]\s*)"#,
        r#"("[^"\n]+"|'[^'\n]+'|[^\s"',;&<>(){}]{4,})"#
    ))
});

/// What keys of well-known services look like, wherever they stand.
static KEYS: LazyLock<Regex> = LazyLock::new(|| {
    made(concat!(
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(-----END [A-Z ]*PRIVATE KEY-----|\z)",
        r"|\b(sk|pk|rk|whsec)[-_][-_A-Za-z0-9]{16,}",
        r"|\b(ghp|gho|ghu|ghs|ghr|github_pat|glpat|xox[abprs])[-_][-_A-Za-z0-9]{10,}",
        r"|\b(AKIA|ASIA)[A-Z0-9]{16}\b|\bAIza[-_A-Za-z0-9]{30,}",
        r"|\beyJ[-_A-Za-z0-9]{8,}\.[-_A-Za-z0-9]{8,}\.[-_A-Za-z0-9]*"
    ))
});

static BEARER: LazyLock<Regex> = LazyLock::new(|| made(r"(?i)\b((?:bearer|basic)\s+)[-_A-Za-z0-9+/=.~]{12,}"));

static IN_ADDRESS: LazyLock<Regex> = LazyLock::new(|| made(r"(://[^/\s:@]*:)[^/\s@]+@"));

fn made(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is right")
}

pub fn text(text: &str) -> String {
    let text = KEYS.replace_all(text, HIDDEN);
    let text = BEARER.replace_all(&text, |found: &Captures| format!("{}{HIDDEN}", &found[1]));
    let text = IN_ADDRESS.replace_all(&text, |found: &Captures| format!("{}{HIDDEN}@", &found[1]));
    NAMED.replace_all(&text, |found: &Captures| format!("{}{HIDDEN}", &found[1])).into_owned()
}

pub fn value(given: &Value) -> Value {
    match given {
        Value::String(words) => Value::String(text(words)),
        Value::Array(all) => all.iter().map(value).collect(),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, one)| match one {
                    Value::String(words) if !words.is_empty() && NAMES.is_match(name) => (name.clone(), HIDDEN.into()),
                    one => (name.clone(), value(one)),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn saved(given: &[Saved]) -> Vec<Saved> {
    given.iter().map(|one| Saved { name: text(&one.name), ..one.clone() }).collect()
}

pub fn record(given: &Record) -> Record {
    let page = |page: &WebPage| WebPage {
        address: text(&page.address),
        title: text(&page.title),
        age: page.age.clone(),
        quotes: page.quotes.iter().map(|quote| text(quote)).collect(),
    };
    let did = |did: &Did| match did {
        Did::Asked { .. } | Did::Unknown => did.clone(),
        Did::Thought { text: thought } => Did::Thought { text: text(thought) },
        Did::Searched { with, queries, pages } => Did::Searched {
            with: with.clone(),
            queries: queries.iter().map(|query| text(query)).collect(),
            pages: pages.iter().map(page).collect(),
        },
        Did::Opened { page: one, picture } => Did::Opened { page: page(one), picture: picture.clone() },
        Did::LookedFor { text: words, page: one } => Did::LookedFor { text: text(words), page: page(one) },
        Did::Used { what, page: one, picture } => {
            Did::Used { what: text(what), page: page(one), picture: picture.clone() }
        }
        Did::Ran { program } => Did::Ran { program: text(program) },
    };
    let acts = given.acts.iter().map(|act| Act {
        did: did(&act.did),
        problem: act.problem.as_ref().map(|problem| text(problem)),
        ..act.clone()
    });
    Record { acts: acts.collect(), about: given.about.as_ref().map(|about| text(about)), ..given.clone() }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn passwords_and_keys_are_hidden() {
        for (from, to) in [
            ("password: hunter22, next", "password: (hidden), next"),
            (r#"{"api_key":"abc def"}"#, r#"{"api_key":(hidden)}"#),
            ("Authorization: Bearer abcdefghijklmnop", "Authorization: Bearer (hidden)"),
            ("postgres://me:s3cret@localhost/home", "postgres://me:(hidden)@localhost/home"),
            ("use sk-made-up-0123456789abcdef now", "use (hidden) now"),
            ("-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\nafter", "(hidden)\nafter"),
        ] {
            assert_eq!(text(from), to);
        }
        let given = json!({ "fields": [{ "password": "x", "name": "Kim" }], "access_token": "y", "tokens": 3 });
        let shown = json!({
            "fields": [{ "password": "(hidden)", "name": "Kim" }], "access_token": "(hidden)", "tokens": 3
        });
        assert_eq!(value(&given), shown);
    }

    #[test]
    fn everything_else_stays() {
        for words in
            ["Where is my password?", "at 10:30, see https://home.example/a?b=c", "1 token was read", "risk-free"]
        {
            assert_eq!(text(words), words);
        }
    }
}
