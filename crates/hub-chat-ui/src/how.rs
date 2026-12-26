//! How an answer came about: what it changed, with the way back, which models it took, and what left the home for it.

use std::{collections::HashSet, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, Window, div, px};
use hub_app::{Account, Loaded, change_details, failure, online, turn_back};
use hub_client::protocol::changes::{CHANGES, Change};
use hub_ui::{Button, DetailRows, Icon, Kind, Notice, Tone};
use hub_views::conversation::{
    Turn,
    made::{costs, in_full, read_elsewhere, sent_in_full},
};
use uuid::Uuid;

use crate::{
    acts::draw_page,
    model_input::{self, Of},
};

pub struct How {
    pub turn: Arc<Turn>,
    /// Where the hub finds what the model got to read, unless that is out of reach.
    of: Option<Of>,
    changes: Loaded<Vec<Change>>,
    /// The ones that the hub is undoing or doing again.
    busy: HashSet<Uuid>,
    said: Option<(Tone, SharedString)>,
}

impl How {
    pub fn new(turn: Arc<Turn>, of: Option<Of>, cx: &mut Context<Self>) -> Self {
        let deeds = turn.deeds.clone();
        if !deeds.is_empty() {
            Loaded::follow(
                cx,
                &[CHANGES],
                |this: &mut Self| &mut this.changes,
                move |session| {
                    let deeds = deeds.clone();
                    async move { session.changes_among(&deeds).await }
                },
            );
        }
        Self { turn, of, changes: Loaded::Loading, busy: HashSet::new(), said: None }
    }

    /// Undoes all that the answer changed, or does it again. Nothing if there is nothing to undo.
    pub fn way_back(&self, cx: &mut Context<Self>) -> Option<Div> {
        let changes = self.changes.ready()?.iter().filter(|change| change.can_undo);
        let (undone, done): (Vec<_>, Vec<_>) = changes.partition(|change| change.undone.is_some());
        let is_undone = done.is_empty();
        let changes = if is_undone { undone } else { done };
        let count: usize = changes.iter().map(|change| change.things.len() + change.more).sum();
        let what = match count {
            0 => return None,
            1 => String::new(),
            count => format!(" {count} changes"),
        };
        let (does, icon) = if is_undone { ("Redo", Icon::Refresh) } else { ("Undo", Icon::Undo) };
        // The last one first, because an earlier one may be about the same things.
        let ids: Vec<Uuid> = changes.iter().map(|change| change.id).collect();
        let is_busy = ids.iter().any(|id| self.busy.contains(id));
        let button = Button::new("way-back", format!("{does}{what}"))
            .icon(icon)
            .kind(Kind::Subtle)
            .small()
            .busy(is_busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                for id in &ids {
                    this.turn_back(*id, is_undone, cx);
                }
            }));
        Some(div().child(button))
    }

    /// What is to say about the last time that somebody undid something.
    pub fn said(&self) -> Option<Notice> {
        self.said.clone().map(|(tone, words)| Notice::new(tone, words))
    }

    fn turn_back(&mut self, id: Uuid, is_undone: bool, cx: &mut Context<Self>) {
        if !self.busy.insert(id) {
            return;
        }
        self.said = None;
        let answer = online(cx, turn_back(Account::session(cx), id, is_undone));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.busy.remove(&id);
                this.said = match answer {
                    Ok(words) => words.map(|words| (Tone::Info, words)),
                    Err(error) => Some((Tone::Critical, failure(&error, cx))),
                };
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for How {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changes: Vec<Change> = self.changes.ready().cloned().unwrap_or_default();
        let changes: Vec<_> = changes
            .iter()
            .map(|change| {
                let (id, is_undone) = (change.id, change.undone.is_some());
                let turn = cx.listener(move |this, _, _, cx| this.turn_back(id, is_undone, cx));
                change_details(change, self.busy.contains(&id), turn, cx)
            })
            .collect();
        let sources = self.turn.sources.iter().enumerate();
        let sources: Vec<_> = sources.map(|(at, page)| draw_page(("source".into(), at), page, cx)).collect();
        let rows = DetailRows::new()
            .row("Sources", sources)
            .changes(changes)
            .model(in_full(&self.turn.made))
            .cost(costs(&self.turn.made));
        let mut sent = self.turn.sent.clone();
        sent.extend(read_elsewhere(&self.turn.made));
        // In a chat between people, each step says it for itself.
        let is_known = self.of.as_ref().is_some_and(|of| matches!(of, Of::Conversation(_)));
        let rows = if is_known || !sent.is_empty() { rows.sent(sent_in_full(&sent)) } else { rows };
        let input = self.of.zip(self.turn.last).filter(|_| !self.turn.made.is_empty()).map(|(of, answer)| {
            Button::new("model-input", "Show model input")
                .icon(Icon::Chip)
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| model_input::open_answer(of, answer, window, cx))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(rows)
            .children(input.map(|input| div().flex().ml(px(-8.)).child(input)))
    }
}
