//! Colors for JSON, in which names look different from what they stand for.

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
use hub_views::conversation::json::{folds, parts};

type Styles = Vec<(Range<usize>, HighlightStyle)>;
type Colors = dyn Fn(&CodeBlock) -> Styles + Send + Sync;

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
        let folds = folds(&text, &self.parts).into_iter();
        self.folds = folds.map(|(first, last)| FoldRange::new(first, last)).collect();
    }

    fn styles(&self, range: &Range<usize>, theme: &dyn HighlightStyleResolver) -> Styles {
        styles(&self.parts, range, theme)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.folds.clone()
    }
}
