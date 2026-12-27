//! What the hub would add because of a letter, wherever somebody looks at it: in a conversation with the assistant or
//! above a mail.

use std::{collections::HashSet, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, EventEmitter, SharedString, Task, Window, div, px};
use hub_app::{
    Account, AskHub, Loaded, can_restore, can_undo, failure, on_change, online, online_aside, open, tick_task,
};
use hub_client::{
    Error, Session,
    protocol::{
        Person,
        calendar::Calendar,
        changes::DeletedBy,
        notices::Thing,
        papers::{Accept, Paper, PaperState, Proposal, ProposalState},
        to_dos::TaskList,
    },
};
use hub_ui::{
    ActiveStyle, Button, Icon, Notice, Picked, StyledText, Sure, Tone, menu, motion::Appears, progress_ring, smooth,
};
use uuid::Uuid;

use crate::{LETTER, TOPICS, edit::Edit};

pub struct Suggestions {
    id: Uuid,
    /// Nothing once somebody has deleted it.
    paper: Loaded<Option<Paper>>,
    pub calendars: Arc<Vec<Calendar>>,
    pub people: Vec<Person>,
    pub lists: Vec<TaskList>,
    pub edit: Option<Edit>,
    /// Proposals and the paper itself, while the hub is busy with them.
    pub busy: HashSet<Uuid>,
    trouble: Option<SharedString>,
}

/// It gets another height because of what somebody clicked, which should stay where it is.
pub struct Resizes;

impl EventEmitter<Resizes> for Suggestions {}

impl Suggestions {
    pub fn new(paper: Uuid, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            let load = move |session: Session| async move {
                match session.paper(paper).await {
                    Err(error) if error.is_not_found() => Ok(None),
                    paper => paper.map(Some),
                }
            };
            Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.paper, load);
            on_change(cx, &["calendars", "people", "entities", "to_do_lists"], |this, cx| this.load_home(cx));
            let mut this = Self {
                id: paper,
                paper: Loaded::Loading,
                calendars: Arc::default(),
                people: vec![],
                lists: vec![],
                edit: None,
                busy: HashSet::new(),
                trouble: None,
            };
            this.load_home(cx);
            this
        })
    }

    /// The newest letter that somebody finds in this place, such as a conversation by mail.
    pub fn of(place: Thing, cx: &mut App) -> Task<Result<Option<Uuid>, Error>> {
        let session = Account::session(cx);
        online_aside(cx, async move { session.paper_at(&place).await })
    }

    fn load_home(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer =
            online(cx, async move { tokio::try_join!(session.calendars(), session.people(), session.task_lists()) });
        cx.spawn(async move |this, cx| {
            // Without an answer, what was there stays. The letter says what is wrong.
            let Ok((calendars, people, lists)) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.calendars = Arc::new(calendars);
                this.people = people.into_iter().map(|person| person.person).collect();
                this.lists = lists;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn start_edit(&mut self, proposal: &Proposal, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = Some(Edit::new(proposal, window, cx));
        cx.emit(Resizes);
        cx.notify();
    }

    pub fn stop_edit(&mut self, cx: &mut Context<Self>) {
        self.edit = None;
        cx.emit(Resizes);
        cx.notify();
    }

    /// Asks the hub for something that gives the paper back as it is then.
    fn ask<F>(
        &mut self,
        busy: Vec<Uuid>,
        call: impl FnOnce(Session) -> F,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<Paper, Error>> + Send + 'static,
    {
        self.busy.extend(&busy);
        self.trouble = None;
        cx.ask(call(Account::session(cx)), move |this, answer, cx| {
            this.busy.retain(|id| !busy.contains(id));
            match answer {
                Ok(paper) => {
                    this.paper = Loaded::Ready(Some(paper));
                    then(this, cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Adds proposals, one of them maybe with the changes somebody made.
    pub fn accept(&mut self, proposals: &[Uuid], cx: &mut Context<Self>) {
        let paper = self.id;
        let edit = self.edit.as_ref().filter(|edit| proposals.contains(&edit.proposal));
        let changed = match edit.map(|edit| (edit.proposal, edit.done(cx))) {
            // It has no name.
            Some((_, None)) => return,
            Some((edited, Some(what))) => Some((edited, what)),
            None => None,
        };
        let accept = proposals.iter().map(|id| Accept {
            proposal: *id,
            changed: changed.as_ref().filter(|(edited, _)| edited == id).map(|(_, what)| what.clone()),
        });
        let accept: Vec<_> = accept.collect();
        let ids = proposals.to_vec();
        self.ask(
            ids.clone(),
            async move |session| session.accept_proposals(paper, &accept).await,
            move |this, cx| {
                this.edit = None;
                can_undo(move |session| take_back(session, paper, ids), cx);
            },
            cx,
        );
    }

    pub fn dismiss(&mut self, proposal: Uuid, cx: &mut Context<Self>) {
        let paper = self.id;
        let then = move |_: &mut Self, cx: &mut Context<Self>| {
            can_undo(move |session| take_back(session, paper, vec![proposal]), cx);
        };
        self.ask(vec![proposal], async move |session| session.dismiss_proposal(paper, proposal).await, then, cx);
    }

    pub fn take_back(&mut self, proposal: Uuid, cx: &mut Context<Self>) {
        let paper = self.id;
        let call = async move |session: Session| session.take_back_proposal(paper, proposal).await;
        self.ask(vec![proposal], call, |_, _| {}, cx);
    }

    /// Marks a task as done that was added from here, or not any more.
    pub fn tick(&mut self, proposal: Uuid, is_done: bool, cx: &mut Context<Self>) {
        let mark = move |this: &mut Self, is_done, cx: &mut Context<Self>| {
            let Loaded::Ready(Some(paper)) = &mut this.paper else { return None };
            let proposal = paper.proposals.iter_mut().find(|one| one.id == proposal)?;
            let task = proposal.task.as_mut()?;
            task.task.is_done = is_done;
            cx.notify();
            Some(task.id)
        };
        // Shown right away. The hub has the last word.
        let Some(task) = mark(self, is_done, cx) else { return };
        let worked = tick_task(task, is_done, cx);
        cx.spawn(async move |this, cx| {
            if !worked.await {
                _ = this.update(cx, |this, cx| mark(this, !is_done, cx));
            }
        })
        .detach();
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        let paper = self.id;
        self.ask(vec![paper], async move |session| session.read_paper_again(paper).await, |_, _| {}, cx);
    }

    fn ask_to_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (this, paper) = (cx.weak_entity(), self.id);
        let share = move |cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.ask(vec![paper], async move |session| session.share_paper(paper).await, |_, _| {}, cx);
            });
        };
        let words = "Everyone at home will be able to open it, including from events in a shared calendar.";
        Sure::ask("Share this document?", words, "Share", "Cancel", share, window, cx);
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let paper = self.id;
        self.busy.insert(paper);
        let session = Account::session(cx);
        cx.ask(async move { session.delete_paper(paper).await }, move |this, answer, cx| {
            this.busy.remove(&paper);
            match answer {
                Ok(DeletedBy { change }) => {
                    this.paper = Loaded::Ready(None);
                    can_restore("Document deleted", change, cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn open_original(&mut self, paper: &Paper, cx: &mut Context<Self>) {
        let Some(original) = paper.originals.first().filter(|original| !open::is_program(&original.name)) else {
            return;
        };
        let (session, id) = (Account::session(cx), original.file);
        let opened = open::open(id, &original.name, async move |path| session.download(id, &path).await, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = opened.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// What somebody can do with the letter itself.
    fn more(&self, paper: &Paper, cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut options = vec![(Picked::from("Open original").icon(Icon::File), Deed::Open)];
        options.push((Picked::from("Process again").icon(Icon::Refresh), Deed::ReadAgain));
        if !paper.is_shared() {
            options.push((Picked::from("Share with everyone at home").icon(Icon::People), Deed::Share));
        }
        options.push((Picked::from("Delete").icon(Icon::Delete).divided(), Deed::Delete));
        let (options, deeds): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let (this, original) = (cx.weak_entity(), paper.clone());
        let trigger = Button::icon_only("letter-more", Icon::More, "More");
        menu("letter-menu", trigger, Anchor::TopRight, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| match deeds[index] {
                Deed::Open => this.open_original(&original, cx),
                Deed::ReadAgain => this.read_again(cx),
                Deed::Share => this.ask_to_share(window, cx),
                Deed::Delete => this.delete(cx),
            });
        })
    }

    fn head(&self, paper: &Paper, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let written = paper.written.map(|date| date.strftime("%-d %B %Y").to_string());
        let sender = Some(paper.sender.clone()).filter(|sender| !sender.is_empty());
        let from: Vec<_> = [sender, written].into_iter().flatten().collect();
        // Those that are on their way still count, so that the button stays as it is until all of them are there. What
        // is in a calendar already is for somebody to look at first.
        let all = paper.proposals.iter().filter(|proposal| {
            self.busy.contains(&proposal.id) || (proposal.state == ProposalState::Waiting && proposal.already.is_none())
        });
        let all: Vec<_> = all.map(|proposal| proposal.id).collect();
        let is_read = paper.state == PaperState::Read;
        let add_all = (is_read && all.len() > 1 && self.edit.is_none()).then(|| {
            let words = if all.len() == 2 { "Add both".into() } else { format!("Add all {}", all.len()) };
            Button::new("add-all", words)
                .primary()
                .busy(all.iter().any(|proposal| self.busy.contains(proposal)))
                .on_click(cx.listener(move |this, _, _, cx| this.accept(&all, cx)))
        });
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(LETTER.size(px(22.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(paper.title.clone()))
                    .when(!from.is_empty(), |this| {
                        this.child(div().text_caption(&style).truncate().child(from.join(", ")))
                    }),
            )
            .children(add_all)
            .child(self.more(paper, cx))
    }

    fn below(&self, paper: &Paper, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        match &paper.state {
            PaperState::Reading => div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(8.))
                .child(progress_ring("being-read", px(18.), cx))
                .child(div().text_body(&style).child("Processing document"))
                .into_any_element(),
            PaperState::Failed { reason } => Notice::new(Tone::Caution, "Couldn't read this document")
                .text(reason.clone())
                .child(
                    div().pt(px(8.)).flex().child(
                        Button::new("again", "Try again")
                            .icon(Icon::Refresh)
                            .busy(self.busy.contains(&self.id))
                            .on_click(cx.listener(|this, _, _, cx| this.read_again(cx))),
                    ),
                )
                .into_any_element(),
            PaperState::Read if paper.proposals.is_empty() => {
                Notice::new(Tone::Success, "Nothing to add").into_any_element()
            }
            PaperState::Read => {
                let waits = paper.proposals.iter().filter(|proposal| proposal.state == ProposalState::Waiting);
                // With a button for all of them, the others are quieter.
                let is_only = waits.count() < 2;
                let cards = paper.proposals.iter().map(|proposal| {
                    let id = proposal.id;
                    let card = smooth(SharedString::from(format!("card-{id}")));
                    let card = div().child(card.child(self.proposal(proposal, is_only, cx)));
                    card.appears(SharedString::from(format!("proposal-{id}"))).into_any_element()
                });
                let cards: Vec<_> = cards.collect();
                div().flex().flex_col().gap(px(8.)).children(cards).into_any_element()
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Deed {
    Open,
    ReadAgain,
    Share,
    Delete,
}

async fn take_back(session: Session, paper: Uuid, proposals: Vec<Uuid>) -> Result<(), Error> {
    for proposal in proposals {
        session.take_back_proposal(paper, proposal).await?;
    }
    Ok(())
}

impl Render for Suggestions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.paper {
            Loaded::Ready(None) => {
                let style = cx.style();
                let words = div().text_caption(&style).text_color(style.colors.text_tertiary);
                words.child("Document deleted").into_any_element()
            }
            Loaded::Ready(Some(paper)) => {
                let paper = paper.clone();
                let head = self.head(&paper, cx);
                let below = self.below(&paper, cx);
                let trouble = self.trouble.clone();
                let trouble = trouble.map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(head)
                    .child(smooth("trouble").in_gap(px(12.)).children(trouble))
                    .child(smooth("below").child(below))
                    .into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        div().id(SharedString::from(format!("letter-{}", self.id))).w_full().child(content)
    }
}
