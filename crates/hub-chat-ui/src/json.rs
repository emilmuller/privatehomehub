//! Colors for JSON, in which names look different from what they stand for. The highlighter for all languages gives both
//! the same color, and most of what tools say is JSON.

use std::{
    ops::Range,
    rc::Rc,
    sync::{Arc, LazyLock},
};

use gpui_kit::base::{
    input::{FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope},
    text::CodeBlock,
};
use gpui_kit::component::input::EditorState;
use gpui_kit::{Context, HighlightStyle, SharedString, Window};
use hub_ui::code_colors;

type Styles = Vec<(Range<usize>, HighlightStyle)>;
type Colors = dyn Fn(&CodeBlock) -> Styles + Send + Sync;

/// What each part is, by the names that themes have for it, in their order.
fn parts(text: &str) -> Vec<(Range<usize>, &'static str)> {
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

/// The styles of all letters in this range, also of those without one.
fn styles(parts: &[(Range<usize>, &'static str)], range: &Range<usize>, theme: &dyn HighlightStyleResolver) -> Styles {
    let first = parts.partition_point(|(part, _)| part.end <= range.start);
    let mut styles = Styles::new();
    let mut at = range.start;
    for (part, kind) in parts[first..].iter().take_while(|(part, _)| part.start < range.end) {
        let (start, end) = (part.start.max(range.start), part.end.min(range.end));
        if at < start {
            styles.push((at..start, HighlightStyle::default()));
        }
        styles.push((start..end, theme.style(kind).unwrap_or_default()));
        at = end;
    }
    if at < range.end {
        styles.push((at..range.end, HighlightStyle::default()));
    }
    styles
}

/// For blocks of code. Always the same two, because a block is only colored again when it gets another one.
pub fn colors(is_dark: bool) -> Arc<Colors> {
    static BOTH: LazyLock<[Arc<Colors>; 2]> = LazyLock::new(|| {
        [false, true].map(|is_dark| -> Arc<Colors> {
            let theme = code_colors(is_dark);
            Arc::new(move |block: &CodeBlock| {
                let code = block.code();
                styles(&parts(&code), &(0..code.len()), &*theme)
            })
        })
    });
    BOTH[usize::from(is_dark)].clone()
}

/// For the full view.
pub fn highlighter() -> InputHighlighterFactory {
    Rc::new(|_| Some(Box::<Json>::default()))
}

#[derive(Default)]
struct Json {
    parts: Vec<(Range<usize>, &'static str)>,
    folds: Vec<FoldRange>,
}

impl InputHighlighter for Json {
    fn language(&self) -> SharedString {
        "json".into()
    }

    fn update(&mut self, _: Option<InputEdit>, text: &Rope, _: bool, _: &mut Window, _: &mut Context<EditorState>) {
        let text = text.to_string();
        self.parts = parts(&text);
        self.folds = folds(&text, &self.parts);
    }

    fn styles(&self, range: &Range<usize>, theme: &dyn HighlightStyleResolver) -> Styles {
        styles(&self.parts, range, theme)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.folds.clone()
    }
}

/// Everything between two brackets that takes more than two lines.
fn folds(text: &str, parts: &[(Range<usize>, &'static str)]) -> Vec<FoldRange> {
    let (mut line, mut at) = (0, 0);
    let (mut open, mut folds) = (Vec::new(), Vec::new());
    for (part, _) in parts.iter().filter(|(_, kind)| *kind == "punctuation") {
        line += text[at..part.start].matches('\n').count();
        at = part.start;
        match &text[part.clone()] {
            "{" | "[" => open.push(line),
            "}" | "]" => {
                if let Some(start) = open.pop().filter(|start| line > start + 1) {
                    folds.push(FoldRange::new(start, line));
                }
            }
            _ => {}
        }
    }
    folds.sort_by_key(|fold: &FoldRange| fold.start_line);
    folds.dedup_by_key(|fold| fold.start_line);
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
        let folds: Vec<_> = folds(text, &parts(text)).iter().map(|fold| (fold.start_line, fold.end_line)).collect();
        assert_eq!(folds, [(0, 6), (1, 4)]);
    }
}
