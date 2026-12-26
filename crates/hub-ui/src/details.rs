use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, Role, SharedString, Window, div, px};

use crate::{ActiveStyle, StyledText, fold_arrow, high, smooth};

/// Wide enough for the longest of [`DetailRows`]' own names.
const NAMES: f32 = 84.;

/// What is behind one line about something that happened. Everywhere in the app it is the same names in the same order, and
/// only those that there is something to say about: status, reason, sources, changes, who sees it, which model it was, what
/// it cost, and what left the home.
#[derive(IntoElement, Default)]
pub struct DetailRows {
    rows: Vec<(SharedString, Vec<AnyElement>)>,
    is_narrow: bool,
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

    /// For what the line above already names, across the whole width.
    pub fn whole(self, what: impl IntoElement) -> Self {
        self.row("", [what.into_any_element()])
    }
}

/// The last line of a [`Card`](crate::Card) without an edge, for something that the hub does by itself: when, for how long,
/// how it is protected and what leaves the home. It is closed until somebody asks, so the page stays short.
#[derive(IntoElement)]
pub struct Details {
    id: ElementId,
    name: SharedString,
    rows: DetailRows,
    is_alone: bool,
    is_in_list: bool,
}

impl Details {
    pub fn new(id: impl Into<ElementId>, rows: DetailRows) -> Self {
        Self { id: id.into(), name: "Details".into(), rows, is_alone: false, is_in_list: false }
    }

    /// For a card that has nothing else in it, so that people know what the details are about.
    pub fn alone(mut self, name: impl Into<SharedString>) -> Self {
        (self.name, self.is_alone) = (name.into(), true);
        self
    }

    /// For the list beside a page. It has no room for names and words next to each other.
    pub fn in_list(mut self) -> Self {
        (self.is_in_list, self.rows.is_narrow) = (true, true);
        self
    }
}

impl RenderOnce for Details {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let opened = window.use_keyed_state((self.id.clone(), "open"), cx, |_, _| false);
        let is_open = *opened.read(cx);
        let style = cx.style();
        let c = &style.colors;
        let (side, height, inside) = if self.is_in_list { (10., 32., 32.) } else { (20., 40., 42.) };
        let line = div()
            .id("line")
            .role(Role::Button)
            .aria_label(self.name.clone())
            .aria_expanded(is_open)
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(high(height))
            .px(px(side))
            .when(self.is_in_list, |this| this.rounded(px(7.)))
            .text_body(&style)
            .text_color(c.text_secondary)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(move |_, _, cx| {
                opened.update(cx, |is_open, cx| {
                    *is_open = !*is_open;
                    cx.notify();
                });
            })
            .child(fold_arrow(is_open, px(14.), cx))
            .child(self.name);
        let rows = div().pl(px(inside)).pr(px(side)).pt(px(2.)).pb(px(16.)).child(self.rows);
        div()
            .id(self.id)
            .when(!self.is_alone, |this| this.border_t_1().border_color(c.divider))
            .child(line)
            .child(smooth("rows").children(is_open.then_some(rows)))
    }
}

impl RenderOnce for DetailRows {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let rows = self.rows.into_iter().map(|(name, all)| {
            let all = div().min_w_0().flex().flex_col().gap(px(4.)).text_color(c.text).children(all);
            if name.is_empty() {
                return all;
            }
            let name = div().flex_none().text_color(c.text_tertiary).child(name);
            match self.is_narrow {
                true => div().flex().flex_col().gap(px(1.)).child(name).child(all),
                false => div().flex().gap(px(12.)).child(name.w(px(NAMES))).child(all.flex_1()),
            }
        });
        div().flex().flex_col().gap(px(8.)).text_caption(&style).children(rows.collect::<Vec<_>>())
    }
}
