//! Finds the most common slips against `docs/wording.md` in the texts of all crates. What it finds it also corrects in
//! words, so whoever adds a text sees at once what to write instead. It reads the code as text and needs no other crate,
//! so `cargo test -p hub-wording` takes a second.

use std::sync::LazyLock;

use regex::Regex;

/// Where something is said, and to whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In an app. All of it is read by people.
    App,
    /// In the hub: errors and notifications, but also what the AI is told.
    Hub,
}

/// What a text is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    /// JavaScript, which screens and plugins are made of.
    Script,
}

struct Rule {
    /// What gives it away.
    finds: Regex,
    /// What to write.
    instead: &'static str,
    /// Whether it only counts in the apps, because what the AI is told is longer and more exact.
    only_in_apps: bool,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let rule = |only_in_apps, finds: &str, instead| Rule {
        finds: Regex::new(&format!("(?i){finds}")).expect("a valid pattern"),
        instead,
        only_in_apps,
    };
    vec![
        // Something that has a name is described.
        rule(false, r"^what (it|they|i|you) (did|does|know|knows|made)$", "the name of it: Query, Input, Memory"),
        rule(false, r"\bwhat came (back|of it)\b", "Result or Output"),
        rule(false, r"\bhow it came to this\b", "Version history"),
        rule(true, r"\b(takes?|took|taken|taking)( \w+)? back\b", "Undo, Delete or Unsend"),
        rule(true, r"\b(brings?|brought|bringing)( \w+)? back\b", "Restore"),
        rule(true, r"\bput in order\b", "Organize"),
        rule(true, r"\bout of reach\b", "Offline, or can't connect"),
        rule(true, r"\b(is|are) on (its|their|the) way\b", "Sending, Uploading or Downloading"),
        rule(true, r"\bsealed\b", "encrypted"),
        // Other words than everyone uses.
        rule(false, r"\b(some|every|any)body\b", "someone, everyone or anyone"),
        // Other homes are connected, too, and a group is not all of a home.
        rule(
            true,
            r"\beveryone (sees|signs|can (see|read|open|use|edit|change))\b|\bfor everyone[.?!]",
            "who that is: everyone at home, everyone in this chat, everyone who can see it",
        ),
        rule(true, r"\bby (itself|themselves)\b|\bon its own\b", "automatically"),
        rule(true, r"\bswitch(es|ed|ing)? (it |them )?(on|off)\b", "turn on or turn off"),
        rule(true, r"\bat the moment\b", "right now, or nothing"),
        rule(true, r"\bfor good\b", "permanently"),
        rule(true, r"\blook(s|ed|ing)? after\b", "manage"),
        rule(
            false,
            r"^(that|this|it) (did not|didn't|does not|doesn't) work\b",
            "Something went wrong, or what failed",
        ),
        rule(
            true,
            r"\b(cannot|could not|does not|do not|did not|is not|are not|was not|will not|has not|have not)\b",
            "the contraction: can't, couldn't, doesn't",
        ),
        // Reassurance and good cheer.
        rule(false, r"\bnothing (gets|is) lost\b|\brest assured\b|\bno worries\b|\bdon't worry\b", "nothing"),
        rule(
            false,
            r"\b(happy to help|feel free to|let me know if|i hope this helps|great question|here's what i)\b",
            "nothing",
        ),
        // The words and shapes that everyone knows from AI.
        rule(
            false,
            r"\b(delve|seamless(ly)?|effortless(ly)?|leverag(e|es|ing)|empower(s|ing)?|elevate|supercharge|tapestry|cutting-edge|game-changer|holistic|worth noting|at its core|unlock the (power|potential))\b",
            "it plainly, or nothing",
        ),
        rule(false, r"\bnot (just|only) [^.?!]{1,60}[,;] (but|it's|it is)\b", "only what is so"),
        rule(false, r"\w — \w", "two sentences, or a comma"),
        rule(false, r"\w\.\.\.", "… as one character"),
    ]
});

/// One text that should be worded another way.
#[derive(Debug, PartialEq, Eq)]
pub struct Slip {
    pub line: usize,
    pub found: String,
    pub instead: &'static str,
}

/// Everything in this source code that people or the AI read, and that is worded in a way that gives an AI away.
pub fn slips(source: &str, language: Language, place: Place) -> Vec<Slip> {
    let mut found = Vec::new();
    for text in texts(source, language) {
        let rules = RULES.iter().filter(|rule| place == Place::App || !rule.only_in_apps);
        for rule in rules {
            if let Some(slip) = rule.finds.find(&text.words) {
                let around = |at: usize, step: isize| {
                    let mut end = at.saturating_add_signed(step).min(text.words.len());
                    while !text.words.is_char_boundary(end) {
                        end -= 1;
                    }
                    end
                };
                let shown = &text.words[around(slip.start(), -30)..around(slip.end(), 30)];
                found.push(Slip { line: text.line, found: shown.replace('\n', " "), instead: rule.instead });
            }
        }
    }
    found
}

struct Text {
    line: usize,
    words: String,
}

/// The texts of a source file that begin like a label or a sentence. What begins with a small letter is a name, a piece
/// of a log or a cause that is put behind something else. Tests and logs are for us.
fn texts(source: &str, language: Language) -> Vec<Text> {
    let code = source.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default();
    let mut found = Vec::new();
    let mut rest = code;
    let mut line = 1;
    let mut before = String::new();
    while let Some(first) = rest.chars().next() {
        let (length, literal) = if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), None)
        } else if language == Language::Script && ['"', '\'', '`'].contains(&first) {
            let (length, text) = quoted(rest, first);
            (length, Some(text))
        } else if let Some((length, text)) = raw(rest).filter(|_| can_be_raw(&before)) {
            (length, Some(text.to_owned()))
        } else if first == '"' {
            let (length, text) = quoted(rest, first);
            (length, Some(text))
        } else if first == '\'' {
            (character(rest), None)
        } else {
            (first.len_utf8(), None)
        };
        if let Some(words) = literal {
            let is_said = words.trim().contains(' ')
                && words.trim_start_matches(|letter: char| !letter.is_alphabetic()).starts_with(char::is_uppercase);
            if is_said && !is_for_us(&before) {
                found.push(Text { line, words });
            }
            before.clear();
        } else if rest.starts_with("//") {
            before.clear();
        } else {
            before.push(first);
            if before.len() > 200 {
                before = before.chars().skip(100).collect();
            }
        }
        line += rest[..length].matches('\n').count();
        rest = &rest[length..];
    }
    found
}

/// Whether what stands in front of a text puts it into a log or a message for programmers.
fn is_for_us(before: &str) -> bool {
    static LOG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(tracing::\w+!|\b(debug|info|warn|error|panic|unreachable|todo|assert\w*)!|\.expect)\s*\([^;{]*$")
            .expect("a valid pattern")
    });
    LOG.is_match(before)
}

/// Whether an `r` after this is not the end of a name. A `b` in front of it makes bytes of the text.
fn can_be_raw(before: &str) -> bool {
    !before.strip_suffix('b').unwrap_or(before).ends_with(|c: char| c.is_alphanumeric() || c == '_')
}

/// The length of a raw text such as `r#"…"#`, and what is in it.
fn raw(rest: &str) -> Option<(usize, &str)> {
    let marks = rest.strip_prefix('r')?;
    let hashes = marks.len() - marks.trim_start_matches('#').len();
    let text = marks[hashes..].strip_prefix('"')?;
    let end = text.find(&format!("\"{}", "#".repeat(hashes)))?;
    Some((1 + hashes + 1 + end + 1 + hashes, &text[..end]))
}

/// The length of a text in quotes, and what it says when lines that go on are put together.
fn quoted(rest: &str, quote: char) -> (usize, String) {
    let mut words = String::new();
    let mut letters = rest.char_indices().skip(1).peekable();
    while let Some((at, letter)) = letters.next() {
        match letter {
            letter if letter == quote => return (at + 1, words),
            '\\' => match letters.next() {
                Some((_, '\n')) => while letters.next_if(|(_, letter)| letter.is_whitespace()).is_some() {},
                Some((_, 'n')) => words.push('\n'),
                Some((_, other)) => words.push(other),
                None => {}
            },
            letter => words.push(letter),
        }
    }
    (rest.len(), words)
}

/// The length of a character such as `'"'`, or of the mark in front of a lifetime.
fn character(rest: &str) -> usize {
    let mut letters = rest.char_indices().skip(1);
    match letters.next() {
        Some((_, '\\')) => {
            rest[2..].char_indices().skip(1).find(|(_, letter)| *letter == '\'').map_or(1, |(at, _)| at + 3)
        }
        Some(_) => match letters.next() {
            Some((at, '\'')) => at + 1,
            _ => 1,
        },
        None => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(usize, &'static str)> {
        slips(source, Language::Rust, Place::App).into_iter().map(|slip| (slip.line, slip.instead)).collect()
    }

    #[test]
    fn it_finds_what_people_read() {
        assert_eq!(found("\n\nlabel(\"What it did\")")[0].0, 3);
        assert_eq!(found("text(\"The app starts \\\n    by itself\")"), [(1, "automatically")]);
        assert_eq!(found("text(r#\"Everybody can \"see\" it\"#)"), [(1, "someone, everyone or anyone")]);
        assert_eq!(found("let quote = '\"'; let line = '\\''; text(\"This cannot be read\")").len(), 1);
        assert_eq!(found("const MARK: &[u8] = br\"\\\"; text(\"It is sealed\")"), [(1, "encrypted")]);
        assert_eq!(found("fn a<'a>(text: &'a str) { text(\"It is sealed\") }"), [(1, "encrypted")]);
    }

    #[test]
    fn it_leaves_alone_what_only_we_read() {
        assert!(found("// What it did, by itself\nlet name = \"somebody-else\";").is_empty());
        assert!(found("tracing::warn!(%error, \"Nothing can be kept by itself\");").is_empty());
        assert!(found("Err(\"the hub cannot be reached\")").is_empty());
        assert!(found("fn a() {}\n#[cfg(test)]\nmod tests {\n assert_eq!(a(), \"Everybody is here\");\n}").is_empty());
        assert!(slips("PROMPT = \"You do not know what somebody else wrote\"", Language::Rust, Place::Hub).len() == 1);
    }

    #[test]
    fn it_reads_scripts() {
        let script = "const plain = 'What it did'; // What it made\nempty(`Everybody has ${n}`, \"It's sealed\")";
        let found: Vec<_> = slips(script, Language::Script, Place::App).into_iter().map(|slip| slip.line).collect();
        assert_eq!(found, [1, 2, 2]);
    }
}
