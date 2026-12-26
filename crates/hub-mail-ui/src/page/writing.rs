//! What somebody writes: their drafts, and what goes out at a time that they chose. In the list these behave like
//! conversations: a click opens one, keys go through them, and several can be picked at once.

use super::{list::nothing, *};
use crate::{leaving, when};

/// What a menu offers for one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deed {
    Edit,
    Time,
    SendNow,
    /// It becomes a draft again.
    Stop,
    Delete,
}

impl MailPage {
    /// Whether the list has what somebody writes, and not conversations.
    pub(super) fn lists_drafts(&self, cx: &App) -> bool {
        matches!(self.here, Here::Drafts | Here::Scheduled) && self.words(cx).is_empty()
    }

    /// Those in the list that is here, if it has such.
    fn drafts_here(&self, cx: &App) -> Vec<Draft> {
        let post = self.post.read(cx);
        match self.here {
            _ if !self.lists_drafts(cx) => Vec::new(),
            Here::Drafts => post.open_drafts().cloned().collect(),
            _ => post.scheduled().into_iter().map(|(_, draft)| draft.clone()).collect(),
        }
    }

    /// Everything in the list that is here, in its order.
    pub(super) fn listed(&self, cx: &App) -> Vec<Uuid> {
        match self.lists_drafts(cx) {
            true => self.drafts_here(cx).iter().map(|draft| draft.id).collect(),
            false => self.list.ready().into_iter().flatten().map(|line| line.id).collect(),
        }
    }

    /// Which of them is open.
    pub(super) fn opened(&self, cx: &App) -> Option<Uuid> {
        let open = self.open.as_ref().map(|open| open.read(cx));
        match self.here {
            _ if !self.lists_drafts(cx) => open.map(|open| open.id),
            Here::Drafts => {
                let writing = self.writing.as_ref().or(open.and_then(|open| open.answer.as_ref()));
                writing.map(|writing| writing.read(cx).draft.id)
            }
            _ => self.waiting,
        }
    }

    /// Those that a key or a button is about.
    pub(super) fn meant_drafts(&self, cx: &App) -> Vec<Uuid> {
        match self.chosen.is_empty() {
            _ if !self.lists_drafts(cx) => Vec::new(),
            true => self.opened(cx).into_iter().collect(),
            false => self.chosen.iter().copied().collect(),
        }
    }

    /// Opens one from the list. The list keeps the keys, so that somebody can go on through it or delete what they see.
    pub(super) fn show_draft(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.drafts_here(cx).into_iter().find(|draft| draft.id == id) else { return };
        if self.here == Here::Drafts {
            self.write(draft, false, window, cx);
        } else {
            match draft.thread {
                Some(thread) => self.show(thread, window, cx),
                None => self.close(cx),
            }
            self.waiting = Some(id);
        }
        self.anchor = Some(id);
        cx.notify();
    }

    /// To one of them from somewhere else in the app. The list may not have it yet.
    pub fn go_to_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let is_leaving = matches!(draft.state, DraftState::Waiting { .. } | DraftState::Sending);
        self.go_to(if is_leaving { Here::Scheduled } else { Here::Drafts }, self.mailbox, window, cx);
        if !is_leaving {
            return self.write(draft, false, window, cx);
        }
        if let Some(thread) = draft.thread {
            self.show(thread, window, cx);
        }
        (self.waiting, self.anchor) = (Some(draft.id), Some(draft.id));
        cx.notify();
    }

    /// Into the text of what is open.
    pub(super) fn begin_typing(&self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = || self.open.as_ref().and_then(|open| open.read(cx).answer.clone());
        if let Some(writing) = self.writing.clone().or_else(answer) {
            writing.update(cx, |writing, cx| writing.focus_later(window, cx));
        }
    }

    pub(super) fn delete_drafts(&mut self, ids: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let opened = self.opened(cx);
        let next = opened.filter(|id| ids.contains(id)).map(|_| next_of(&self.listed(cx), &ids));
        if next.is_some() {
            // Otherwise it would save what is deleted.
            let answer = self.open.as_ref().and_then(|open| open.read(cx).answer.clone());
            if let Some(writing) = self.writing.clone().or(answer) {
                writing.update(cx, |writing, _| writing.let_go());
            }
        }
        self.chosen.clear();
        self.post.update(cx, |post, cx| post.delete_drafts(ids, cx));
        match next {
            Some(Some(next)) => {
                self.close(cx);
                self.show_draft(next, window, cx);
            }
            Some(None) => self.close(cx),
            None => cx.notify(),
        }
    }

    pub(super) fn drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let drafts = self.drafts_here(cx);
        if drafts.is_empty() {
            return match self.here {
                Here::Drafts => nothing(("No drafts", "Unsent emails are saved here."), cx),
                _ => nothing(("No scheduled emails", "Emails you send later wait here."), cx),
            };
        }
        let count = drafts.len();
        self.arrange(drafts.iter().map(|draft| draft.id), window, cx);
        let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
            let now = ZonedDateTime::now();
            let open = this.opened(cx).filter(|_| this.chosen.is_empty());
            let drafts = drafts.get(range).unwrap_or_default();
            drafts.iter().map(|draft| this.placed(draft.id, this.draft_row(draft, open, &now, cx))).collect::<Vec<_>>()
        });
        let list = uniform_list("drafts", count, rows).track_scroll(&self.scroll);
        with_bar(list.size_full().px(px(6.)), &self.scroll).into_any_element()
    }

    fn draft_row(&self, draft: &Draft, open: Option<Uuid>, now: &ZonedDateTime, cx: &mut Context<Self>) -> AnyElement {
        let id = draft.id;
        let delete = Button::icon_only(("delete-draft", id.as_u64_pair().1), Icon::Delete, "Delete draft").on_click(
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.delete_drafts(vec![id], window, cx);
            }),
        );
        let choose = cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.choose(id, cx);
        });
        let is_chosen = self.chosen.contains(&id);
        self.keys
            .row(lines::draft(draft, is_chosen, now, delete, choose, cx), is_chosen || open == Some(id), cx)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.click(id, event, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !this.chosen.contains(&id) {
                        this.chosen.clear();
                    }
                    let about = if this.chosen.is_empty() { vec![id] } else { this.meant_drafts(cx) };
                    let (options, deeds): (Vec<_>, Vec<_>) = this.draft_deeds(about.len()).into_iter().unzip();
                    let this = cx.weak_entity();
                    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
                        let (about, deed) = (about.clone(), deeds[index]);
                        let _ = this.update(cx, |this, cx| this.act_on_drafts(about, deed, window, cx));
                    };
                    open_menu(event.position, options, pick, window, cx);
                }),
            )
            .into_any_element()
    }

    fn draft_deeds(&self, count: usize) -> Vec<(Picked, Deed)> {
        let mut deeds = Vec::new();
        if count == 1 {
            deeds.push((Picked::from("Edit").icon(Icon::Edit).keys("Enter"), Deed::Edit));
            if self.here == Here::Scheduled {
                deeds.push((Picked::from("Change time").icon(Icon::Clock), Deed::Time));
                deeds.push((Picked::from("Send now").icon(Icon::Send), Deed::SendNow));
                deeds.push((Picked::from("Cancel and keep as a draft").icon(Icon::Close).divided(), Deed::Stop));
            }
        }
        deeds.push((Picked::from("Delete").icon(Icon::Delete).keys("Del"), Deed::Delete));
        deeds
    }

    fn act_on_drafts(&mut self, ids: Vec<Uuid>, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = ids.first().copied() else { return };
        match deed {
            Deed::Delete => self.delete_drafts(ids, window, cx),
            Deed::Edit => self.edit_draft(id, window, cx),
            Deed::Time => self.reschedule(id, window, cx),
            Deed::SendNow => self.send_scheduled(id, None, cx),
            Deed::Stop => self.stop(id, cx),
        }
    }

    pub(super) fn edit_draft(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.here == Here::Scheduled {
            return self.stop_and_open(id, window, cx);
        }
        self.show_draft(id, window, cx);
        self.begin_typing(window, cx);
    }

    /// The tools of what is open or picked in this list.
    pub(super) fn draft_tools(&self, toolbar: Toolbar, cx: &mut Context<Self>) -> Toolbar {
        let meant = self.meant_drafts(cx);
        // What somebody writes in has a button for that itself.
        if meant.is_empty() || (self.writing.is_some() && self.chosen.is_empty()) {
            return toolbar;
        }
        let hint = if meant.len() == 1 { "Delete draft (Del)" } else { "Delete drafts (Del)" };
        let delete = Button::icon_only("delete-drafts", Icon::Delete, hint)
            .on_click(cx.listener(|this, _, window, cx| this.delete_drafts(this.meant_drafts(cx), window, cx)));
        let time = (self.here == Here::Scheduled && meant.len() == 1).then(|| {
            Button::icon_only("change-time", Icon::Clock, "Change time").on_click(cx.listener(|this, _, window, cx| {
                if let Some(id) = this.meant_drafts(cx).first() {
                    this.reschedule(*id, window, cx);
                }
            }))
        });
        time.into_iter().fold(toolbar, Toolbar::right).right(delete)
    }

    /// An email that begins a conversation, as long as it waits for its time.
    /// Something that goes out later, if it is open.
    pub(super) fn waiting_draft(&self, cx: &App) -> Option<Box<Draft>> {
        let id = self.waiting?;
        self.post.read(cx).drafts.iter().find(|draft| draft.id == id).cloned().map(Box::new)
    }

    pub(super) fn waiting_pane(&self, draft: &Draft, cx: &mut Context<Self>) -> AnyElement {
        let id = draft.id;
        let style = cx.style();
        let this = cx.weak_entity();
        let act = move |act: leaving::Act, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match act {
                leaving::Act::Edit => this.stop_and_open(id, window, cx),
                leaving::Act::SendNow => this.send_scheduled(id, None, cx),
            });
        };
        div()
            .id("waiting")
            .size_full()
            .scrolls()
            .child(
                div()
                    .w_full()
                    .max_w(px(780.))
                    .mx_auto()
                    .px(px(28.))
                    .pt(px(4.))
                    .pb(px(40.))
                    .child(div().text_title(&style).child(words::subject(&draft.content.subject)))
                    .child(leaving::card(draft, act, cx)),
            )
            .into_any_element()
    }

    fn reschedule(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let now = when::now();
        let moments = when::to_send(now);
        let options = when::options("Send later", &moments, now);
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let this = this.clone();
            let then = move |at, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.send_scheduled(id, Some(at), cx));
            };
            when::picked(&moments, index, "Send later", "Schedule", then, window, cx);
        };
        open_menu(window.mouse_position(), options, pick, window, cx);
    }

    /// Lets it go out at another time, or in a moment.
    pub(super) fn send_scheduled(&mut self, id: Uuid, at: Option<Timestamp>, cx: &mut Context<Self>) {
        let remind_at = self.post.read(cx).drafts.iter().find(|draft| draft.id == id).and_then(|draft| draft.remind_at);
        let how = SendDraft { version: None, at, remind_at };
        self.about_draft(async move |session| session.send_mail(id, &how).await.map(drop), cx);
        if at.is_none() {
            gone("Sending…", async move |session: Session| session.stop_mail(id).await.map(drop), cx);
        }
    }

    fn stop(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.about_draft(async move |session| session.stop_mail(id).await.map(drop), cx);
    }

    /// Nothing goes out while somebody still changes it.
    pub(super) fn stop_and_open(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.stop_mail(id).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(draft) => {
                    this.here = Here::Drafts;
                    this.write(draft, false, window, cx);
                    this.begin_typing(window, cx);
                }
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn about_draft<F>(&mut self, call: impl FnOnce(Session) -> F, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

/// What to show once these are gone from a list: the one behind them, or the one before.
pub(super) fn next_of(listed: &[Uuid], gone: &[Uuid]) -> Option<Uuid> {
    let at = listed.iter().position(|id| gone.contains(id))?;
    let stays = |id: &&Uuid| !gone.contains(id);
    listed[at..].iter().find(stays).or(listed[..at].iter().rfind(stays)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_deleting_somebody_sees_the_next_one() {
        let all: Vec<Uuid> = (1..=4).map(Uuid::from_u128).collect();
        assert_eq!(next_of(&all, &all[1..2]), Some(all[2]));
        assert_eq!(next_of(&all, &all[1..]), Some(all[0]), "there is none behind them");
        assert_eq!(next_of(&all, &[all[0], all[2]]), Some(all[1]));
        assert_eq!(next_of(&all, &all), None);
    }
}
