//! What a step was given and its result, each in the colors of the language it is written in.

use std::sync::LazyLock;

use gpui_kit::base::text::{CodeBlock, TextViewStyle};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, ElementId, SharedString, Window, div, px, rems};
use hub_ui::{ActiveStyle, StyledText};
use hub_views::conversation::Step;
use regex::Regex;
use serde_json::{Map, Value};

use crate::{json, look};

/// Longer values get a block of their own.
const SHORT: usize = 80;
/// Longer JSON gets a line for each value.
const ONE_LINE: usize = 100;

/// A text and the language it is written in, by the name that code blocks have for it. Nothing for plain words.
#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub language: Option<String>,
    pub text: SharedString,
    /// More than 1 if it is from the middle of a file.
    pub first_line: usize,
}

/// What a tool was given: its short values, and everything long under its name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Given {
    pub values: Vec<(SharedString, SharedString)>,
    pub codes: Vec<(SharedString, Code)>,
}

impl Code {
    fn new(language: Option<&str>, text: impl Into<SharedString>) -> Self {
        Self { language: language.map(str::to_owned), text: text.into(), first_line: 1 }
    }

    /// Words, whatever they look like.
    pub fn plain(text: impl Into<SharedString>) -> Self {
        Self::new(None, text)
    }

    /// In the language that the text itself looks like.
    pub fn of(text: &str) -> Self {
        match kind_of(text) {
            Some(Kind::Json) => Self::new(Some("json"), laid_out(text, text.len() > ONE_LINE)),
            Some(Kind::Rows) => {
                let rows: Vec<String> = text.lines().map(|row| laid_out(row, false)).collect();
                Self::new(Some("json"), rows.join("\n"))
            }
            Some(Kind::Other(language)) => Self::new(Some(language), text.to_owned()),
            None => Self::new(None, text.to_owned()),
        }
    }

    pub fn command(text: &str) -> Self {
        static CMDLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$env:|\b[A-Z][a-z]+-[A-Z][a-z]+").unwrap());
        Self::new(Some(if CMDLET.is_match(text) { "powershell" } else { "bash" }), text.to_owned())
    }

    /// All of a file, in the language that its name ends with.
    pub fn file(name: &str, text: impl Into<SharedString>) -> Self {
        Self::new(Some(name.rsplit('.').next().unwrap_or(name)), text)
    }

    /// What somebody is asked to allow, before a tool does it.
    pub fn asked(tool: &str, details: &str) -> Self {
        match tool {
            "run_command" => Self::command(details),
            "change_data" => Self::new(Some("sql"), details.to_owned()),
            _ => Self::of(details),
        }
    }

    /// The result of a tool.
    pub fn output(given: &Value, output: &str) -> Self {
        let output = output.trim_end();
        let Some((language, (first_line, text))) = file_of(given).zip(without_numbers(output)) else {
            return Self::of(output);
        };
        Self { language: Some(language.to_owned()), text: text.into(), first_line }
    }

    /// How many spaces each level is further in, as most lines have it.
    pub fn indentation(&self) -> usize {
        const USUAL: usize = 4;
        let mut found = [0_usize; 9];
        let mut before = 0;
        for line in self.text.lines().filter(|line| !line.trim().is_empty()) {
            let now = line.len() - line.trim_start_matches(' ').len();
            if let Some(count) = now.checked_sub(before).and_then(|by| found.get_mut(by)) {
                *count += 1;
            }
            before = now;
        }
        // The shorter one if there are as many of both.
        let most = (2..found.len()).rev().max_by_key(|by| found[*by]).unwrap_or(USUAL);
        if found[most] == 0 { USUAL } else { most }
    }

    /// Only the beginning, for a place with little room.
    pub fn shortened(self) -> Self {
        const MOST: usize = 4000;
        match self.text.char_indices().nth(MOST) {
            Some((end, _)) => Self { text: format!("{}\n…", &self.text[..end]).into(), ..self },
            None => self,
        }
    }

    pub fn is_json(&self) -> bool {
        self.language.as_deref() == Some("json")
    }

    /// It can be selected, and long lines go on in the next one.
    pub fn draw(&self, id: impl Into<ElementId>, cx: &App) -> AnyElement {
        let style = cx.style();
        let ticks = self.text.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1;
        let fence = "`".repeat(ticks);
        let block = format!("{fence}{}\n{}\n{fence}", self.language.as_deref().unwrap_or("text"), self.text);
        // It would only say which language it is.
        let nothing = |_: &CodeBlock, _: &mut Window, _: &mut App| gpui_kit::Empty;
        if self.is_json() {
            let colors = TextViewStyle::from_theme(cx.global::<gpui_kit::base::Theme>());
            let view = gpui_kit::base::TextView::markdown(id, block).selectable(true).code_block_actions(nothing);
            let view = view.style(colors.with_paragraph_gap(rems(0.)).with_code_block(look::bare(&style)));
            return view.shared_code_block_highlighter(json::colors(style.dark)).into_any_element();
        }
        let view = TextView::markdown(id, block).selectable(true).code_block_actions(nothing);
        view.style(look::bare_code(&style)).into_any_element()
    }
}

impl Given {
    /// Without what the title of the step says already.
    pub fn of(step: &Step) -> Self {
        let mut given = Self::from(&*step.given);
        given.values.retain(|(_, value)| value.trim().trim_end_matches('.') != &*step.title);
        given
    }

    fn from(input: &Value) -> Self {
        let Value::Object(fields) = input else { return Self::default() };
        let mut given = Self::default();
        for (name, value) in fields {
            let known = |text: &str| known_language(name, text, fields);
            let name = SharedString::from(in_words(name));
            match value {
                Value::Null => {}
                Value::String(text) => match known(text) {
                    Some(code) => given.codes.push((name, code)),
                    None if text.len() <= SHORT && !text.contains('\n') => {
                        given.values.push((name, text.clone().into()));
                    }
                    None => given.codes.push((name, Code::of(text))),
                },
                Value::Array(items) if items.is_empty() => {}
                Value::Array(items) if items.iter().all(Value::is_string) => {
                    let texts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                    if let Some(code) = known(&texts.join(";\n\n")) {
                        given.codes.push((name, code));
                    } else if texts.iter().map(|text| text.len() + 2).sum::<usize>() <= SHORT {
                        given.values.push((name, texts.join(", ").into()));
                    } else {
                        given.codes.push((name, Code::new(None, texts.join("\n"))));
                    }
                }
                Value::Object(inside) if inside.is_empty() => {}
                Value::Array(_) | Value::Object(_) => given.codes.push((name, Code::of(&value.to_string()))),
                other => given.values.push((name, other.to_string().into())),
            }
        }
        given
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.codes.is_empty()
    }

    /// The short values, with their names in front.
    pub fn draw_values(&self, cx: &App) -> Option<Div> {
        let style = cx.style();
        let c = &style.colors;
        let one = |(name, value): &(SharedString, SharedString)| {
            div()
                .flex()
                .max_w_full()
                .gap(px(6.))
                .child(div().flex_none().text_color(c.text_tertiary).child(name.clone()))
                .child(div().min_w_0().text_color(c.text).child(value.clone()))
        };
        (!self.values.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(18.))
                .gap_y(px(2.))
                .text_caption(&style)
                .children(self.values.iter().map(one))
        })
    }
}

/// `from_line` is “From line”.
fn in_words(name: &str) -> String {
    let mut letters = name.chars().map(|letter| if letter == '_' { ' ' } else { letter });
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

/// Some values say by their name what they are.
fn known_language(name: &str, text: &str, fields: &Map<String, Value>) -> Option<Code> {
    match name {
        "sql" | "statements" => Some(Code::new(Some("sql"), text.to_owned())),
        "command" => Some(Code::command(text)),
        // Whatever the hub itself runs is written in it.
        "code" => Some(Code::new(Some("javascript"), text.to_owned())),
        "text" | "content" => Some(Code::new(Some(ending(fields)?), text.to_owned())),
        _ => None,
    }
}

fn file_of(given: &Value) -> Option<&str> {
    ending(given.as_object()?)
}

/// How the name of the file ends that this is about. A name without an ending can say it, too, such as `Makefile`.
fn ending(fields: &Map<String, Value>) -> Option<&str> {
    let name = fields.get("path")?.as_str()?.rsplit(['/', '\\']).next()?;
    Some(name.rsplit('.').next().unwrap_or(name)).filter(|ending| ending.chars().all(char::is_alphanumeric))
}

/// The lines of a file come with their numbers. Returns the first one and the lines on their own.
fn without_numbers(output: &str) -> Option<(usize, String)> {
    let numbered = |line: &'_ str| {
        let (number, _) = line.split_once('\t')?;
        number.parse::<usize>().ok()
    };
    let first = numbered(output.lines().next()?)?;
    let lines = output.lines().enumerate().map(|(at, line)| match numbered(line) {
        Some(number) if number == first + at => line.split_once('\t').map_or("", |(_, text)| text),
        _ => line,
    });
    Some((first, lines.collect::<Vec<_>>().join("\n")))
}

enum Kind {
    Json,
    /// A value in JSON on each line, such as the rows of a table.
    Rows,
    Other(&'static str),
}

/// Only what is certain, because words in the colors of a program are harder to read than plain ones.
fn kind_of(text: &str) -> Option<Kind> {
    static SQL: LazyLock<Regex> = LazyLock::new(|| {
        let words = r"select\s[\s\S]*\sfrom|insert\s+into|update\s+\S+\s+set|delete\s+from|with\s+\S+\s+as\s*\(|(create|alter|drop)\s+(table|view|index|or)";
        Regex::new(&format!(r"^(?i:(\s*--.*\n)*\s*(?<words>{words})\s)")).unwrap()
    });
    // Sentences begin with one capital letter, such as "Select a trip from the list".
    let is_sql = |text: &str| {
        let start = SQL.captures(text).map(|found| found["words"].chars().take(2).collect::<String>());
        start.is_some_and(|start| start == start.to_lowercase() || start == start.to_uppercase())
    };
    static DIFF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^(diff --git |@@ -\d+(,\d+)? \+\d+)").unwrap());
    let is_json = |text: &str| {
        let text = text.trim();
        text.starts_with(['{', '[']) && serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok()
    };
    let text = text.trim();
    if is_json(text) {
        return Some(Kind::Json);
    }
    // The last line may say that there is more.
    let rows = text.lines().filter(|line| is_json(line)).count();
    if rows > 0 && rows + 1 >= text.lines().count() {
        return Some(Kind::Rows);
    }
    let start = text.get(..60).unwrap_or(text).to_lowercase();
    let language = match () {
        () if start.starts_with("<!doctype html") || start.starts_with("<html") => "html",
        () if start.starts_with("<?xml") || start.starts_with("<svg") => "xml",
        () if start.starts_with("#!") && start.contains("python") => "python",
        () if start.starts_with("#!") && start.contains("node") => "javascript",
        () if start.starts_with("#!") => "bash",
        () if is_sql(text) => "sql",
        () if DIFF.is_match(text) => "diff",
        () if start.starts_with("# ") || text.contains("\n## ") => "markdown",
        () => return None,
    };
    Some(Kind::Other(language))
}

/// JSON with room between its parts, and in a line for each value if it `is_long`. What is laid out already stays.
fn laid_out(json: &str, is_long: bool) -> String {
    let json = json.trim();
    if json.contains('\n') || !json.starts_with(['{', '[']) {
        return json.to_owned();
    }
    let mut out = String::with_capacity(json.len() * 2);
    let (mut depth, mut in_text, mut is_escaped) = (0, false, false);
    let line = |out: &mut String, depth: usize| {
        if is_long {
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
        }
    };
    let mut letters = json.chars().peekable();
    while let Some(letter) = letters.next() {
        if in_text {
            out.push(letter);
            in_text = is_escaped || letter != '"';
            is_escaped = !is_escaped && letter == '\\';
            continue;
        }
        match letter {
            '{' | '[' => {
                out.push(letter);
                if let Some(end) = letters.next_if(|next| matches!(next, '}' | ']')) {
                    out.push(end);
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = usize::saturating_sub(depth, 1);
                line(&mut out, depth);
                out.push(letter);
            }
            ',' if is_long => {
                out.push(letter);
                line(&mut out, depth);
            }
            ',' | ':' => out.extend([letter, ' ']),
            letter if letter.is_whitespace() => {}
            '"' => {
                in_text = true;
                out.push(letter);
            }
            letter => out.push(letter),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn language(text: &str) -> Option<String> {
        Code::of(text).language
    }

    #[test]
    fn everything_long_has_its_language() {
        let given = Given::from(&json!({
            "database": "home", "sql": "select 1", "command": "ls -la", "code": "let a = 1;", "nothing": null,
            "path": "src/main.rs", "text": "fn main() {}", "tables": ["a", "b"], "input": { "to": 3 },
        }));
        let values: Vec<_> = given.values.iter().map(|(name, value)| format!("{name}={value}")).collect();
        assert_eq!(values, ["Database=home", "Path=src/main.rs", "Tables=a, b"]);
        let codes = given.codes.iter().map(|(name, code)| (name.as_ref(), code.language.as_deref().unwrap()));
        let codes: std::collections::BTreeMap<_, _> = codes.collect();
        let wanted = [("Sql", "sql"), ("Command", "bash"), ("Code", "javascript"), ("Text", "rs"), ("Input", "json")];
        assert_eq!(codes, wanted.into());
        assert_eq!(Code::command("Get-ChildItem -Recurse").language.as_deref(), Some("powershell"));
    }

    #[test]
    fn lines_are_further_in_as_the_file_has_it() {
        let by = |text: &str| Code::file("a.py", text.to_owned()).indentation();
        assert_eq!(by("def a():\n    if b:\n        c\n\n    d(e,\n      f)\ndef g():\n    h"), 4);
        assert_eq!(by("a {\n  b {\n    c\n  }\n}"), 2);
        assert_eq!(by("a\n\tb\nc"), 4);
        assert_eq!(by(""), 4);
    }

    #[test]
    fn a_text_is_only_taken_for_code_if_it_is() {
        assert_eq!(language("{\"a\":1}\n{\"a\":2}\n[98 more rows]").as_deref(), Some("json"));
        assert_eq!(language("-- All\nselect a\nfrom b where c").as_deref(), Some("sql"));
        assert_eq!(language("UPDATE trips SET days = 3").as_deref(), Some("sql"));
        assert_eq!(language("<!DOCTYPE html>\n<p>Hi").as_deref(), Some("html"));
        assert_eq!(language("diff --git a/x b/x\n").as_deref(), Some("diff"));
        for words in ["Select a trip from the list, please", "With friends as (almost) always", "[not] json", "3", ""] {
            assert_eq!(language(words), None, "{words}");
        }
    }

    #[test]
    fn json_gets_room() {
        let rows = Code::of("{\"trip\":\"To: Crete, \\\"yes\\\"\",\"n\":[1,2]}\n{\"trip\":null,\"n\":[]}");
        assert_eq!(&*rows.text, "{\"trip\": \"To: Crete, \\\"yes\\\"\", \"n\": [1, 2]}\n{\"trip\": null, \"n\": []}");
        assert_eq!(
            laid_out("{\"a\":{\"b\":[1]},\"c\":{}}", true),
            "{\n  \"a\": {\n    \"b\": [\n      1\n    ]\n  },\n  \"c\": {}\n}"
        );
    }

    #[test]
    fn a_file_comes_without_its_numbers() {
        let code = Code::output(&json!({ "path": "a/list.py" }), "7\timport os\n8\t\n9\tx = 1\t# 2\n[3 more lines.]");
        assert_eq!((code.first_line, code.language.as_deref()), (7, Some("py")));
        assert_eq!(&*code.text, "import os\n\nx = 1\t# 2\n[3 more lines.]");
        assert_eq!(Code::output(&json!({ "path": "a.py" }), "Saved").language, None);
    }
}
