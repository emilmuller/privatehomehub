//! The parts of a text in JSON, so that names look different from what they stand for. The highlighters for all languages
//! give both the same color, and most of what tools say is JSON.

use std::ops::Range;

/// What each part is, by the names that themes have for it, in their order.
pub fn parts(text: &str) -> Vec<(Range<usize>, &'static str)> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let start = at;
        at += 1;
        let kind = match byte {
            b'"' => {
                while let Some(&byte) = bytes.get(at) {
                    at += if byte == b'\\' { 2 } else { 1 };
                    if byte == b'"' {
                        break;
                    }
                }
                at = at.min(bytes.len());
                let next = bytes[at..].iter().find(|byte| !byte.is_ascii_whitespace());
                if next == Some(&b':') { "property" } else { "string" }
            }
            b'-' | b'0'..=b'9' => {
                at += count(&bytes[at..], |byte| byte.is_ascii_alphanumeric() || b".+-".contains(&byte));
                "number"
            }
            b'a'..=b'z' => {
                at += count(&bytes[at..], |byte| byte.is_ascii_lowercase());
                match &text[start..at] {
                    "true" | "false" => "boolean",
                    "null" => "constant",
                    _ => continue,
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' => "punctuation",
            _ => continue,
        };
        // The end of a text that was cut off may be in the middle of a letter.
        if text.is_char_boundary(at) {
            parts.push((start..at, kind));
        }
    }
    parts
}

fn count(bytes: &[u8], belongs: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|byte| belongs(**byte)).count()
}

/// Everything between two brackets that takes more than two lines, by its first and its last one.
pub fn folds(text: &str, parts: &[(Range<usize>, &'static str)]) -> Vec<(usize, usize)> {
    let (mut line, mut at) = (0, 0);
    let (mut open, mut folds) = (Vec::new(), Vec::new());
    for (part, _) in parts.iter().filter(|(_, kind)| *kind == "punctuation") {
        line += text[at..part.start].matches('\n').count();
        at = part.start;
        match &text[part.clone()] {
            "{" | "[" => open.push(line),
            "}" | "]" => {
                if let Some(start) = open.pop().filter(|start| line > start + 1) {
                    folds.push((start, line));
                }
            }
            _ => {}
        }
    }
    folds.sort_by_key(|(start, _)| *start);
    folds.dedup_by_key(|(start, _)| *start);
    folds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_not_values() {
        let text = r#"{"a \" b": "ø:", "n" : [-1.5e3, true, null]} more"#;
        let parts: Vec<_> = parts(text).into_iter().map(|(range, kind)| (&text[range], kind)).collect();
        let parts: Vec<_> = parts.into_iter().filter(|(_, kind)| *kind != "punctuation").collect();
        let wanted = [
            (r#""a \" b""#, "property"),
            ("\"ø:\"", "string"),
            ("\"n\"", "property"),
            ("-1.5e3", "number"),
            ("true", "boolean"),
            ("null", "constant"),
        ];
        assert_eq!(parts, wanted);
        assert!(super::parts("\"cut off \\").len() == 1 && super::parts("").is_empty());
    }

    #[test]
    fn long_values_fold() {
        let text = "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {}\n}";
        assert_eq!(folds(text, &parts(text)), [(0, 6), (1, 4)]);
    }
}
