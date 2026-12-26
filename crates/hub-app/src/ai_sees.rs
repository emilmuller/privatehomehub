//! Asks people once whether the AI may look at something by itself, and lets them change that later. Each part of the hub
//! that sends something to a model in the background does it in this way, so that people always see what is sent, to whom
//! and what it costs before anything is.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div, px};
use hub_client::{
    Session,
    protocol::ai::{AiMaySee, AiSees, LetAiSee},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, offer, on_off, row, smooth};
use hub_views::ai_sees::{MaySee, about, asked, names, place, question};

use crate::{
    AI_MODELS, Account, Loaded, MODELS_BY_TASK, OWN_MODELS_BY_TASK, did_not_work, go_to_part, online, seen_by_icon,
};

/// What the AI may look at, as the hub says.
struct Answers {
    what: AiSees,
    all: Loaded<Vec<AiMaySee>>,
}

impl Answers {
    fn follow<V: 'static>(
        what: AiSees,
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + Clone + 'static,
    ) -> Self {
        // The hub tells the same when somebody chooses another model.
        let ask = |session: Session| async move { session.ai().may_see().await };
        Loaded::follow(cx, &["order"], move |this: &mut V| &mut place(this).all, ask);
        Self { what, all: Loaded::Loading }
    }

    fn all(&self) -> impl Iterator<Item = &AiMaySee> {
        self.all.ready().into_iter().flatten().filter(|one| one.what == self.what)
    }

    /// Seen at once. The hub says the same a moment later.
    fn set<V: 'static>(
        &mut self,
        allowed: bool,
        is_meant: impl Fn(&AiMaySee) -> bool,
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
    ) {
        let what = self.what;
        let mut spaces = Vec::new();
        for one in self.all.ready_mut().into_iter().flatten().filter(|one| one.what == what && one.yours) {
            if is_meant(one) {
                (one.allowed, one.asks) = (allowed, false);
                spaces.push(one.space);
            }
        }
        let session = Account::session(cx);
        let answer = online(cx, async move {
            let mut all = None;
            for space in spaces {
                all = Some(session.ai().let_see(LetAiSee { what, space, allowed }).await?);
            }
            Ok(all)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(Some(all)) => place(this).all = Loaded::Ready(all),
                    Ok(None) => {}
                    Err(error) => {
                        did_not_work("Couldn't save your choice.", &error, cx);
                        // What it was before is on the hub.
                        let session = Account::session(cx);
                        let again = online(cx, async move { session.ai().may_see().await });
                        cx.spawn(async move |this, cx| {
                            let Ok(all) = again.await else { return };
                            let _ = this.update(cx, |this: &mut V, cx| {
                                place(this).all = Loaded::Ready(all);
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

/// The question, for the top of a page. It takes no room once somebody has answered it, and there is none for a model that
/// runs at home. Show it when there is something to look at.
pub struct AskAiSees(Answers);

impl AskAiSees {
    pub fn new(what: AiSees, cx: &mut Context<Self>) -> Self {
        Self(Answers::follow(what, cx, |this: &mut Self| &mut this.0))
    }

    fn answer(&mut self, allowed: bool, cx: &mut Context<Self>) {
        self.0.set(allowed, |one| one.asks, cx, |this| &mut this.0);
    }

    fn card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let asks: Vec<&AiMaySee> = self.0.all().filter(|one| one.asks && one.model.is_some()).collect();
        let text = asked(self.0.what, &asks)?;
        let question = question(self.0.what, &asks);
        let no =
            Button::new("let-ai-not-see", "Don't allow").on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)));
        let yes =
            Button::new("let-ai-see", "Allow").primary().on_click(cx.listener(|this, _, _, cx| this.answer(true, cx)));
        let buttons = vec![no.into_any_element(), yes.into_any_element()];
        Some(div().pt(px(12.)).child(offer(Icon::Assistant, question, text, buttons, cx)).into_any_element())
    }
}

impl Render for AskAiSees {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        smooth("ask-ai-sees").children(self.card(cx))
    }
}

/// The same with switches, for a page of settings: a row for what everybody at home sees, for groups and for what is
/// private.
pub struct AiSeesRows(Answers);

impl AiSeesRows {
    pub fn new(what: AiSees, cx: &mut Context<Self>) -> Self {
        Self(Answers::follow(what, cx, |this: &mut Self| &mut this.0))
    }

    /// What it does and what is sent. None as long as there is no AI.
    pub fn about(&self) -> Option<SharedString> {
        about(self.0.what, self.0.all()).map(Into::into)
    }

    fn row(&self, at: usize, is_first: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let these: Vec<&AiMaySee> = self.0.all().filter(|one| place(one.space) == at).collect();
        let MaySee { one, on, words } = MaySee::of(self.0.what, at, &these)?;
        let icon = seen_by_icon(one.space).size(px(20.)).text_color(cx.style().colors.accent_text);
        let title = names(self.0.what)[at];
        let mut actions = Vec::new();
        // Whose model it is decides who can choose another one.
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        if at == 2 || is_in_charge {
            let part = if at == 2 { OWN_MODELS_BY_TASK } else { MODELS_BY_TASK };
            let model = Button::new(("ai-sees-model", at), "Change model")
                .kind(Kind::Subtle)
                .on_click(move |_, _, cx| go_to_part(AI_MODELS, part, cx));
            actions.push(model.into_any_element());
        }
        if one.yours {
            let turn = cx.listener(move |this: &mut Self, on: &bool, _, cx| {
                this.0.set(*on, |one| place(one.space) == at, cx, |this| &mut this.0);
            });
            let id = ["ai-sees-shared", "ai-sees-groups", "ai-sees-private"][at];
            let turn = on_off(id, title, on, cx, move |on, window, cx| turn(&on, window, cx));
            actions.push(turn.into_any_element());
        }
        Some(row(icon, title, words, actions, is_first, cx).into_any_element())
    }
}

impl Render for AiSeesRows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        for at in 0..3 {
            rows.extend(self.row(at, rows.is_empty(), cx));
        }
        Card::new().flush().children(rows)
    }
}
