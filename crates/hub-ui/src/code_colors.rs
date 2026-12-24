//! The colors of code, everywhere in the app: calm enough to read, and as easy to tell apart in the dark as in the light.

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
    keyword: "#8b3fd9",
    text: "#17795a",
    number: "#b3530a",
    name: "#1764c0",
    function: "#2f55d4",
    kind: "#0b7285",
    tag: "#c02c62",
    quiet: "#7b818c",
    sign: "#6a707c",
};

const DARK: Inks = Inks {
    keyword: "#c9a4ff",
    text: "#8fd9ae",
    number: "#f4b47c",
    name: "#8cc4ff",
    function: "#a5bbff",
    kind: "#7fd4e0",
    tag: "#ff9dbb",
    quiet: "#8d94a1",
    sign: "#a3aab7",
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
            "editor.gutter.background": "#00000000",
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
