//! What the assistant has saved in the hub since somebody said something, right under its answer: each thing by name, and
//! who can see it. The way back is in the line below that.
//!
//! The hub says what a step saved, whatever tool it was. How things are now is asked for again, because somebody may have
//! changed who can see one of them in the meantime.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, EventEmitter, SharedString, Window, div, px};
use hub_app::{AccessChip, Go, Reference, icon_of_kind, seen_by, stands};
use hub_client::protocol::{Audience, access::Saved, changes::How};
use hub_ui::{ActiveStyle, Button, Kind, StyledText, high, paper};
use hub_views::kinds::{kind_in_words, places_in_words};

/// More than these are behind a button.
const FIRST: usize = 3;

const WIDTH: f32 = 560.;

pub struct SavedCard {
    saved: Arc<[Saved]>,
    pub is_open: bool,
}

/// It is about to have another height.
pub struct Resizes;

impl EventEmitter<Resizes> for SavedCard {}

impl SavedCard {
    pub fn new(saved: Arc<[Saved]>, is_open: bool) -> Self {
        Self { saved, is_open }
    }

    pub fn shows(&self, saved: &Arc<[Saved]>) -> bool {
        self.saved == *saved
    }
}

impl Render for SavedCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = if self.is_open { self.saved.len() } else { FIRST };
        let saved = self.saved.clone();
        let rows: Vec<_> = saved.iter().take(shown).enumerate().map(|(at, one)| row(at, one, cx)).collect();
        let more = saved.len().saturating_sub(FIRST);
        let fold = (more > 0).then(|| {
            let words: SharedString =
                if self.is_open { "Show less".into() } else { format!("Show {more} more").into() };
            Button::new("saved-more", words).small().kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                this.is_open = !this.is_open;
                cx.emit(Resizes);
                cx.notify();
            }))
        });
        let radius = px(16.);
        div()
            .relative()
            .w_full()
            .max_w(px(WIDTH))
            .p(px(4.))
            .rounded(radius)
            .child(paper(radius))
            .children(rows)
            .children(fold.map(|fold| div().flex().px(px(6.)).pb(px(2.)).child(fold)))
    }
}

/// One of them as it is now.
struct Now {
    name: String,
    audience: Audience,
    is_gone: bool,
    /// Opens it, if there is a place for it.
    way: Option<Go>,
}

impl Now {
    fn of(one: &Saved, cx: &mut App) -> Self {
        let now = stands(&one.named(), cx);
        let is_gone = one.how == How::Deleted || matches!(now, Some(None));
        let now = now.flatten();
        let audience = now.as_ref().map_or(one.audience, |now| now.audience);
        let about = Reference {
            source: one.source.clone(),
            id: one.id,
            kind: one.kind.clone(),
            part: None,
            at: None,
            audience,
            spot: None,
        };
        let way = about.way(cx).filter(|_| !is_gone);
        Self { name: now.map_or_else(|| one.name.clone(), |now| now.name), audience, is_gone, way }
    }
}

/// What was saved, for places that show many answers under each other.
#[derive(IntoElement)]
pub struct SavedList {
    id: ElementId,
    saved: Vec<Saved>,
    is_short: bool,
}

impl SavedList {
    /// Each in a row of its own.
    pub fn new(id: impl Into<ElementId>, saved: &[Saved]) -> Self {
        Self { id: id.into(), saved: saved.to_vec(), is_short: false }
    }

    /// Only the names of the first of them with who can see each, in a line.
    pub fn short(mut self) -> Self {
        self.is_short = true;
        self
    }
}

impl RenderOnce for SavedList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let list = div().id(self.id).flex();
        if !self.is_short {
            let rows: Vec<_> = self.saved.iter().enumerate().map(|(index, one)| row(index, one, cx)).collect();
            return list.flex_col().children(rows);
        }
        let shown: Vec<_> =
            self.saved.iter().take(FIRST).enumerate().map(|(index, one)| short(index, one, cx)).collect();
        let more = self.saved.len().saturating_sub(FIRST);
        let more = (more > 0).then(|| div().text_caption(&cx.style()).child(format!("and {more} more")));
        list.flex_wrap().items_center().gap_x(px(14.)).gap_y(px(2.)).children(shown).children(more)
    }
}

fn short(index: usize, one: &Saved, cx: &mut App) -> AnyElement {
    let Now { name, audience, is_gone, way } = Now::of(one, cx);
    let style = cx.style();
    let c = &style.colors;
    let accent = c.accent_text;
    let chip = (!is_gone).then(|| AccessChip::new("access", one.named(), audience).icon_only());
    div()
        .id(index)
        .flex()
        .items_center()
        .gap(px(5.))
        .min_w_0()
        .max_w(px(260.))
        .child(icon_of_kind(&one.kind).size(px(13.)).flex_none().text_color(c.text_tertiary))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_caption(&style)
                .when(is_gone, |this| this.text_color(c.text_tertiary).line_through())
                .when(way.is_some(), |this| this.hover(|this| this.text_color(accent)))
                .child(name),
        )
        .children(chip)
        .when_some(way, |this, way| {
            this.cursor_pointer().on_click(move |_, window, cx| {
                cx.stop_propagation();
                way(window, cx);
            })
        })
        .into_any_element()
}

fn row(index: usize, one: &Saved, cx: &mut App) -> AnyElement {
    let Now { name, audience, is_gone, way } = Now::of(one, cx);
    let note: SharedString = match (one.how, one.before.filter(|before| *before != audience)) {
        _ if is_gone => "Deleted".into(),
        (_, Some(before)) => format!("Before: {}", seen_by(before, cx)).into(),
        (How::Added, None) => "Added".into(),
        (How::Changed, None) => "Edited".into(),
        (How::Deleted, None) => "Restored".into(),
    };
    let style = cx.style();
    let c = &style.colors;
    let kind = kind_in_words(&one.kind);
    let under = match &places_in_words(&one.kind, &one.within).collect::<Vec<_>>()[..] {
        [] => kind,
        places => format!("{kind} in {}", places.join(", ")),
    };
    let chip = (!is_gone).then(|| AccessChip::new(("saved-access", index), one.named(), audience));
    div()
        .id(("saved", index))
        .flex()
        .items_center()
        .gap(px(11.))
        .min_h(high(44.))
        .px(px(12.))
        .py(px(5.))
        .rounded(px(10.))
        .when_some(way, |this, way| {
            this.cursor_pointer().hover(|this| this.bg(c.subtle_hover)).on_click(move |_, window, cx| way(window, cx))
        })
        .child(icon_of_kind(&one.kind).size(px(16.)).flex_none().text_color(c.text_secondary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_body(&style)
                        .when(is_gone, |this| this.text_color(c.text_tertiary).line_through())
                        .child(name),
                )
                .child(div().truncate().text_caption(&style).text_color(c.text_tertiary).child(under)),
        )
        .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(note))
        .children(chip)
        .into_any_element()
}
