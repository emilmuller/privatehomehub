//! Exactly what went into a step and what came out of it, in a window of its own. However long it is, only the lines
//! in view are drawn.

use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, SharedString, Window, div, px, uniform_list};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, open_beside};
use serde_json::Value;

use crate::talk::Step;

/// A line that is longer goes on in the next one.
const WIDEST: usize = 104;

struct Exactly {
    lines: Vec<Line>,
    all: String,
    is_copied: bool,
}

enum Line {
    Head(&'static str),
    Text(SharedString),
}

pub fn open(step: &Step, window: &mut Window, cx: &mut App) {
    let parts = [(step.kind.input_name(), written(&step.given)), (step.kind.output_name(), step.output.to_string())];
    let mut lines = Vec::new();
    let mut all = String::new();
    for (name, text) in parts.into_iter().filter(|(_, text)| !text.trim().is_empty()) {
        lines.push(Line::Head(name));
        lines.extend(text.lines().flat_map(broken).map(|line| Line::Text(line.into())));
        all.push_str(&format!("{name}\n\n{}\n\n", text.trim_end()));
    }
    let view = Exactly { lines, all, is_copied: false };
    open_beside(step.title.clone(), px(820.), |_, cx| cx.new(|_| view), window, cx);
}

/// A line in pieces that fit next to nothing else.
fn broken(line: &str) -> Vec<String> {
    let letters: Vec<char> = line.chars().collect();
    match letters.is_empty() {
        true => vec![String::new()],
        false => letters.chunks(WIDEST).map(|piece| piece.iter().collect()).collect(),
    }
}

/// Everything that a tool was given. Longer texts keep their lines, because nobody can read them as JSON.
fn written(given: &Value) -> String {
    let Value::Object(fields) = given else { return String::new() };
    let field = |(name, value): (&String, &Value)| match value {
        Value::String(text) if text.contains('\n') => format!("{name}:\n{text}"),
        Value::String(text) => format!("{name}: {text}"),
        Value::Object(_) | Value::Array(_) => {
            format!("{name}:\n{}", serde_json::to_string_pretty(value).unwrap_or_default())
        }
        other => format!("{name}: {other}"),
    };
    fields.iter().map(field).collect::<Vec<_>>().join("\n")
}

impl Render for Exactly {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let count = self.lines.len();
        let lines = uniform_list(
            "exactly",
            count,
            cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let style = cx.style();
                this.lines[range]
                    .iter()
                    .map(|line| match line {
                        Line::Head(name) => div()
                            .h(px(20.))
                            .font_family(style.text_font.clone())
                            .text_caption(&style)
                            .text_color(style.colors.text_tertiary)
                            .child(*name),
                        Line::Text(text) => div().h(px(20.)).whitespace_nowrap().child(text.clone()),
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .h(px((count as f32 * 20.).clamp(120., 480.)));
        let copy = Button::new("copy-all", if self.is_copied { "Copied" } else { "Copy" })
            .icon(if self.is_copied { Icon::Check } else { Icon::Copy })
            .on_click(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.all.clone()));
                this.is_copied = true;
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(10.))
                    .bg(c.field)
                    .font_family(style.mono_font.clone())
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(c.text_secondary)
                    .child(lines),
            )
            .child(div().flex().justify_end().child(copy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_keep_their_lines_and_long_ones_are_broken() {
        let given = serde_json::json!({ "a": "home", "b": "select 1\nfrom x", "c": 3 });
        assert_eq!(written(&given), "a: home\nb:\nselect 1\nfrom x\nc: 3");
        assert_eq!(broken(&"å".repeat(WIDEST + 1)).len(), 2);
        assert_eq!(broken(""), [""]);
    }
}
