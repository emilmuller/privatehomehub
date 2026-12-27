//! What is written at the top of a file, between two lines with `---`. It should be YAML, but was often written by
//! somebody who never read what that is, such as `globs: *.ts` or `description: Use it when: ...`.

use serde_json::{Map, Value};

/// What stands at the top, and the text below it.
pub fn split(text: &str) -> (Map<String, Value>, &str) {
    let text = text.trim_start_matches('\u{feff}');
    let Some(rest) = text.trim_start().strip_prefix("---").filter(|rest| rest.starts_with(['\n', '\r'])) else {
        return (Map::new(), text);
    };
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        if end > 0 && line.trim_end() == "---" {
            return (read(&rest[..end]), rest[end + line.len()..].trim_start_matches(['\r', '\n']));
        }
        end += line.len();
    }
    // Nothing ends it, so it is a line across the page.
    (Map::new(), text)
}

fn read(yaml: &str) -> Map<String, Value> {
    let parse = |yaml: &str| serde_saphyr::from_str::<Option<Map<String, Value>>>(yaml).ok();
    parse(yaml).or_else(|| parse(&in_quotes(yaml))).map(Option::unwrap_or_default).unwrap_or_else(|| by_line(yaml))
}

/// Puts quotes around everything that stands on the line of its name, unless it has some already.
fn in_quotes(yaml: &str) -> String {
    let lines = yaml.lines().map(|line| {
        let Some((name, value)) = plain(line) else { return line.to_owned() };
        if value.is_empty() || value.starts_with(['"', '\'', '|', '>', '[', '{']) || matches!(value, "true" | "false") {
            return line.to_owned();
        }
        format!("{name}: '{}'", value.replace('\'', "''"))
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Whatever can be saved of it.
fn by_line(yaml: &str) -> Map<String, Value> {
    let lines = yaml.lines().filter_map(plain).filter(|(_, value)| !value.is_empty());
    lines.map(|(name, value)| (name.to_owned(), value.trim_matches(['"', '\'']).into())).collect()
}

/// A line such as `name: value` that belongs to nothing else.
fn plain(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once(':')?;
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
    (is_name && (value.is_empty() || value.starts_with([' ', '\t']))).then(|| (name, value.trim()))
}

/// Something that should be a text, and may be a number, or a date that YAML made something else of.
pub fn text(front: &Map<String, Value>, name: &str) -> Option<String> {
    let text = match front.get(name)? {
        Value::String(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

pub fn is_on(front: &Map<String, Value>, name: &str) -> Option<bool> {
    match front.get(name)? {
        Value::Bool(on) => Some(*on),
        Value::String(text) if text.eq_ignore_ascii_case("true") => Some(true),
        Value::String(text) if text.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// Several things, in a list or with commas between them. A comma in `{ts,tsx}` separates nothing.
pub fn list(front: &Map<String, Value>, name: &str) -> Vec<String> {
    let parts = match front.get(name) {
        Some(Value::Array(all)) => all.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(text)) => {
            let mut depth = 0_i32;
            let between = |c: char| {
                depth += i32::from(c == '{') - i32::from(c == '}');
                matches!(c, ',' | '\n') && depth <= 0
            };
            text.split(between).map(str::to_owned).collect()
        }
        _ => Vec::new(),
    };
    let parts = parts.iter().map(|part| part.trim().trim_matches(['"', '\'']).to_owned());
    parts.filter(|part| !part.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_what_people_really_write() {
        let (front, body) = split("---\nname: a\ndescription: >\n  One\n  two.\n---\n\n# Body\n---\nend");
        assert_eq!((text(&front, "description").as_deref(), body), (Some("One two."), "# Body\n---\nend"));
        // None of these is YAML.
        let (front, _) = split(
            "---\r\ndescription: Use it when: somebody asks\r\nglobs: *.ts, src/**/*.{js,jsx}\r\nalwaysApply: false\r\n---\r\nx",
        );
        assert_eq!(text(&front, "description").as_deref(), Some("Use it when: somebody asks"));
        assert_eq!(list(&front, "globs"), ["*.ts", "src/**/*.{js,jsx}"]);
        assert_eq!(is_on(&front, "alwaysApply"), Some(false));
        let (front, _) = split("---\nname: a\n  broken: [\ndescription: \"b\"\n---\nx");
        assert_eq!(text(&front, "description").as_deref(), Some("b"));
        // Empty, or no such part at all.
        assert_eq!(split("---\n---\nx"), (Map::new(), "x"));
        assert_eq!(split("---\n\n---\nx"), (Map::new(), "x"));
        assert_eq!(split("a\n---\nb"), (Map::new(), "a\n---\nb"));
        assert_eq!(split("---\nnever: ends"), (Map::new(), "---\nnever: ends"));
    }
}
