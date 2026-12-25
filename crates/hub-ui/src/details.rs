use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, Window, div, px};

use crate::{ActiveStyle, StyledText};

/// Wide enough for the longest of [`DetailRows`]' own names.
const NAMES: f32 = 84.;

/// What is behind one line about something that happened. Everywhere in the app it is the same names in the same order, and
/// only those that there is something to say about: status, reason, sources, changes, who sees it, which model it was, what
/// it cost, and what left the home.
#[derive(IntoElement, Default)]
pub struct DetailRows {
    rows: Vec<(SharedString, Vec<AnyElement>)>,
}

impl DetailRows {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether something runs, waits or has failed, with what happens next.
    pub fn status(self, words: Option<impl Into<SharedString>>) -> Self {
        self.lines("Status", words)
    }

    pub fn reason(self, words: Option<impl Into<SharedString>>) -> Self {
        self.lines("Reason", words)
    }

    /// What it looked at.
    pub fn sources(self, all: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.lines("Sources", all)
    }

    pub fn changes(self, all: impl IntoIterator<Item = AnyElement>) -> Self {
        self.row("Changes", all)
    }

    pub fn visible_to(self, words: impl Into<SharedString>) -> Self {
        self.lines("Visible to", [words])
    }

    pub fn model(self, all: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.lines("Model", all)
    }

    /// What the money went to.
    pub fn cost(self, all: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.lines("Cost", all)
    }

    /// Everything that left the home, with where it went. Say so if there is nothing.
    pub fn sent(self, all: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        let mut all: Vec<SharedString> = all.into_iter().map(Into::into).collect();
        if all.is_empty() {
            all.push("Nothing left your home".into());
        }
        self.lines("Sent to", all)
    }

    /// For what the others have no name for. Nothing is there without any lines.
    pub fn lines(self, name: impl Into<SharedString>, all: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        let line = |words| div().child(Into::<SharedString>::into(words)).into_any_element();
        self.row(name, all.into_iter().map(line))
    }

    pub fn row(mut self, name: impl Into<SharedString>, all: impl IntoIterator<Item = AnyElement>) -> Self {
        let all: Vec<_> = all.into_iter().collect();
        if !all.is_empty() {
            self.rows.push((name.into(), all));
        }
        self
    }
}

impl RenderOnce for DetailRows {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let rows = self.rows.into_iter().map(|(name, all)| {
            div()
                .flex()
                .gap(px(12.))
                .child(div().flex_none().w(px(NAMES)).text_color(c.text_tertiary).child(name))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).text_color(c.text).children(all))
        });
        div().flex().flex_col().gap(px(8.)).text_caption(&style).children(rows.collect::<Vec<_>>())
    }
}
