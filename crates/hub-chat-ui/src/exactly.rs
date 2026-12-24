//! All of the input and output of a step, in a window of its own: with colors, line numbers and a search.

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Entity, SharedString, Window, div, px};
use hub_ui::{ActiveStyle, Button, Icon, Segmented, open_beside};

use crate::{
    code::{Code, Given},
    json,
    talk::Step,
};

struct Exactly {
    given: Given,
    /// Everything that is long, one of them in view.
    parts: Vec<(SharedString, Code, Entity<EditorState>)>,
    shown: usize,
    is_copied: bool,
}

pub fn open(step: &Step, window: &mut Window, cx: &mut App) {
    let given = Given::of(&step.given);
    let mut parts = given.codes.clone();
    if let [(name, _)] = &mut parts[..] {
        *name = step.kind.input_name().into();
    }
    if !step.output.trim().is_empty() {
        parts.push((step.kind.output_name().into(), Code::output(&step.given, &step.output)));
    }
    let make = move |window: &mut Window, cx: &mut App| {
        let parts = parts.into_iter().map(|(name, code)| {
            let state = cx.new(|cx| {
                let is_json = code.is_json();
                let state = EditorState::new(window, cx).soft_wrap(true);
                // Other numbers than those of the file would be wrong.
                let state = state.line_number(code.language.is_some() && code.first_line == 1);
                let state = state.language(code.language.clone().unwrap_or_default());
                let mut state = state.default_value(code.text.clone());
                if is_json {
                    state.set_highlighter_factory(json::highlighter(), cx);
                }
                state
            });
            (name, code, state)
        });
        let view = Exactly { given, parts: parts.collect(), shown: 0, is_copied: false };
        cx.new(|_| view)
    };
    open_beside(step.title.clone(), px(860.), make, window, cx);
}

impl Render for Exactly {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let pick = cx.entity().downgrade();
        let names = (self.parts.len() > 1).then(|| {
            let names = self.parts.iter().map(|(name, ..)| name.clone()).collect();
            Segmented::of("parts", names, self.shown, move |at, _, cx| {
                let picked = pick.update(cx, |this, cx| {
                    (this.shown, this.is_copied) = (at, false);
                    cx.notify();
                });
                let _ = picked;
            })
        });
        let copy = Button::new("copy-all", if self.is_copied { "Copied" } else { "Copy" })
            .icon(if self.is_copied { Icon::Check } else { Icon::Copy })
            .on_click(cx.listener(|this, _, _, cx| {
                let Some((_, code, _)) = this.parts.get(this.shown) else { return };
                cx.write_to_clipboard(ClipboardItem::new_string(code.text.to_string()));
                this.is_copied = true;
                cx.notify();
            }));
        let editor = self.parts.get(self.shown).map(|(_, code, state)| {
            // As high as its lines, but never higher than what fits on every screen.
            let lines: usize = code.text.lines().map(|line| 1 + line.chars().count() / 110).sum();
            let editor = Editor::new(state)
                .readonly(true)
                .appearance(false)
                .bordered(false)
                .h(px((lines as f32 + 2.) * 19.).clamp(px(120.), px(520.)))
                .font_family(style.mono_font.clone())
                .text_size(px(12.5));
            div().rounded(px(10.)).overflow_hidden().bg(c.subtle_hover).px(px(6.)).py(px(6.)).child(editor)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(self.given.draw_values(cx))
            .children(editor)
            .child(div().flex().items_center().justify_between().child(div().children(names)).child(copy))
    }
}
