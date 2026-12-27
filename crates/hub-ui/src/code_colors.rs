//! The colors of code, everywhere in the app. They are those of Xcode, some of them a little lighter where they are hard to
//! read in the dark.

use std::sync::{Arc, LazyLock};

use gpui_kit::component::highlighter::HighlightTheme;
use serde_json::{Value, json};

struct Inks {
    keyword: &'static str,
    text: &'static str,
    number: &'static str,
    /// Names of values, such as the keys in JSON.
    name: &'static str,
    function: &'static str,
    kind: &'static str,
    tag: &'static str,
    quiet: &'static str,
    sign: &'static str,
}

const LIGHT: Inks = Inks {
    keyword: "#9b2393",
    text: "#c41a16",
    number: "#1c00cf",
    name: "#815f03",
    function: "#326d74",
    kind: "#0b4f79",
    tag: "#6c36a9",
    quiet: "#5d6c79",
    sign: "#4a4a4d",
};

const DARK: Inks = Inks {
    keyword: "#fc5fa3",
    text: "#fc6a5d",
    number: "#d0bf69",
    name: "#d99a6c",
    function: "#67b7a4",
    kind: "#5dd8ff",
    tag: "#d0a8ff",
    quiet: "#8a97a3",
    sign: "#c2c2c7",
};

/// One of two that never change, so that whoever draws with them can tell that nothing is new.
pub fn code_colors(is_dark: bool) -> Arc<HighlightTheme> {
    static BOTH: LazyLock<[Arc<HighlightTheme>; 2]> = LazyLock::new(|| {
        [("light", LIGHT, HighlightTheme::default_light()), ("dark", DARK, HighlightTheme::default_dark())]
            .map(|(mode, inks, plain)| serde_json::from_value(theme(mode, &inks)).map_or(plain, Arc::new))
    });
    BOTH[usize::from(is_dark)].clone()
}

fn theme(mode: &str, inks: &Inks) -> Value {
    let ink = |color: &str| json!({ "color": color });
    let heavy = |color: &str| json!({ "color": color, "font_weight": 600 });
    let leaning = |color: &str| json!({ "color": color, "font_style": "italic" });
    json!({
        "name": "Private Home Hub",
        "appearance": mode,
        "style": {
            "editor.line_number": inks.quiet,
            "editor.active_line_number": inks.sign,
            "syntax": {
                "attribute": ink(inks.name),
                "boolean": ink(inks.number),
                "comment": leaning(inks.quiet),
                "comment.doc": leaning(inks.quiet),
                "constant": ink(inks.number),
                "constructor": ink(inks.kind),
                "emphasis": { "font_style": "italic" },
                "emphasis.strong": { "font_weight": 700 },
                "enum": ink(inks.kind),
                "function": ink(inks.function),
                "keyword": ink(inks.keyword),
                "label": ink(inks.name),
                "link_text": ink(inks.name),
                "link_uri": ink(inks.name),
                "number": ink(inks.number),
                "operator": ink(inks.sign),
                "preproc": ink(inks.keyword),
                "property": ink(inks.name),
                "punctuation": ink(inks.sign),
                "string": ink(inks.text),
                "string.escape": ink(inks.number),
                "string.regex": ink(inks.number),
                "tag": ink(inks.tag),
                "text.code.span": ink(inks.text),
                "text.literal": ink(inks.text),
                "title": heavy(inks.name),
                "type": ink(inks.kind),
                "variable.special": ink(inks.tag),
                "variant": ink(inks.kind)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_themes_are_ours() {
        for is_dark in [false, true] {
            let colors = code_colors(is_dark);
            assert_eq!(colors.name, "Private Home Hub");
            assert!(colors.style("keyword").and_then(|style| style.color).is_some());
        }
    }
}
