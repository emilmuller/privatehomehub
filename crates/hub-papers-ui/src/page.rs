use std::{collections::HashSet, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, Global, KeyBinding, SharedString, Window,
    actions, div, px,
};
use hub_app::{
    Account, DraggedFiles, Loaded, ask_files, can_undo, failure, keep_in, online, open,
    words::{ago, capital},
};
use hub_client::{
    Error, Session,
    protocol::{
        Person,
        calendar::Calendar,
        papers::{Accept, Paper, PaperState, Proposal, ProposalState},
    },
};
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Icon, Kind, Notice, Picked, RightClickMenu, StyledText, Sure, Tone, Toolbar,
    badge, flyout, glass, list_folds, menu, motion::Rise, page_width, progress_ring, screen, side, side_heading,
    side_title, smooth, to_go_to, with_list,
};
use uuid::Uuid;

use crate::{
    LETTER, PAPERWORK, TOPICS,
    edit::Edit,
    hand_in::{Brought, HandedIn, HandingIn},
    letter::{self, Sheet},
};

actions!(paperwork, [Paste]);

const KEYS: &str = "Paperwork";
const LIST_WIDTH: f32 = 270.;
const DECIDE_WIDTH: f32 = 420.;
/// With less room, the letter is under what the hub made of it and not beside it.
const NARROW: f32 = 1000.;

pub struct Paperwork {
    papers: Loaded<Vec<Paper>>,
    pub calendars: Arc<Vec<Calendar>>,
    pub people: Vec<Person>,
    selected: Option<Uuid>,
    /// What the letter in the middle looks like.
    sheets: Option<(Uuid, Loaded<Vec<Sheet>>)>,
    pub edit: Option<Edit>,
    /// Proposals and papers that the hub is busy with.
    pub busy: HashSet<Uuid>,
    trouble: Option<SharedString>,
    asks_to_share: bool,
    handing_in: Entity<HandingIn>,
    focus: FocusHandle,
}

impl Paperwork {
    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        let page = keep_in(window, cx, |_, cx| Self::new(cx));
        // So that Ctrl+V works right away.
        window.focus(&page.read(cx).focus.clone(), cx);
        page
    }

    fn new(cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.papers, |session| async move { session.papers().await });
        cx.observe_self(|this, cx| this.keep_selected(cx)).detach();
        let handing_in = HandingIn::of(cx);
        cx.observe(&handing_in, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&handing_in, |this, _, HandedIn(paper), cx| {
            this.put(paper.clone());
            this.select(paper.id, cx);
        })
        .detach();
        hub_app::on_change(cx, &["calendars", "people", "entities"], |this, cx| this.load_home(cx));
        let mut page = Self {
            papers: Loaded::Loading,
            calendars: Arc::default(),
            people: vec![],
            selected: None,
            sheets: None,
            edit: None,
            busy: HashSet::new(),
            trouble: None,
            asks_to_share: false,
            handing_in,
            focus: cx.focus_handle(),
        };
        page.load_home(cx);
        page
    }

    fn load_home(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { tokio::try_join!(session.calendars(), session.people()) });
        cx.spawn(async move |this, cx| {
            // Without an answer, what was there stays. The list of letters says what is wrong.
            let Ok((calendars, people)) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.calendars = Arc::new(calendars);
                this.people = people.into_iter().map(|person| person.person).collect();
                cx.notify();
            });
        })
        .detach();
    }

    /// There is always a letter to look at if there is any, first one that waits.
    fn keep_selected(&mut self, cx: &mut Context<Self>) {
        let Some(papers) = self.papers.ready() else { return };
        if !papers.iter().any(|paper| Some(paper.id) == self.selected) {
            self.selected = papers.iter().find(|paper| paper.waits()).or(papers.first()).map(|paper| paper.id);
        }
        let shown = self.sheets.as_ref().map(|(paper, _)| *paper);
        if let Some(selected) = self.selected
            && shown != Some(selected)
        {
            self.sheets = Some((selected, Loaded::Loading));
            let session = Account::session(cx);
            let answer = online(cx, async move { session.paper_pages(selected).await });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this, cx| {
                    let loaded = match answer {
                        Ok(pages) => Loaded::Ready(pages.into_iter().map(Sheet::from).collect()),
                        Err(error) => Loaded::Failed(failure(&error, cx)),
                    };
                    // Somebody may look at another one by now.
                    if let Some((_, sheets)) = this.sheets.as_mut().filter(|(paper, _)| *paper == selected) {
                        *sheets = loaded;
                    }
                    cx.notify();
                })
            })
            .detach();
            cx.notify();
        }
    }

    pub fn select(&mut self, paper: Uuid, cx: &mut Context<Self>) {
        self.selected = Some(paper);
        self.edit = None;
        self.trouble = None;
        self.asks_to_share = false;
        cx.notify();
    }

    fn put(&mut self, paper: Paper) {
        let Loaded::Ready(papers) = &mut self.papers else { return };
        match papers.iter_mut().find(|other| other.id == paper.id) {
            Some(known) => *known = paper,
            None => papers.insert(0, paper),
        }
    }

    pub fn choose(&mut self, window: &Window, cx: &mut Context<Self>) {
        let chosen = ask_files("Add document", None, window);
        let handing_in = self.handing_in.clone();
        cx.spawn(async move |_, cx| {
            let paths = chosen.await;
            handing_in.update(cx, |handing_in, cx| handing_in.bring_files(paths, cx));
        })
        .detach();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            self.handing_in.update(cx, |handing_in, cx| handing_in.paste(item, cx));
        }
    }

    pub fn start_edit(&mut self, proposal: &Proposal, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = Some(Edit::new(proposal, window, cx));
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
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.busy.retain(|id| !busy.contains(id));
                match answer {
                    Ok(paper) => {
                        this.put(paper);
                        then(this, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Adds proposals, one of them maybe with the changes somebody made.
    pub fn accept(&mut self, paper: Uuid, proposals: &[Uuid], cx: &mut Context<Self>) {
        let edit = self.edit.as_ref().filter(|edit| proposals.contains(&edit.proposal));
        let changed = edit.map(|edit| (edit.proposal, edit.done(cx)));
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

    pub fn dismiss(&mut self, paper: Uuid, proposal: Uuid, cx: &mut Context<Self>) {
        let then = move |_: &mut Self, cx: &mut Context<Self>| {
            can_undo(move |session| take_back(session, paper, vec![proposal]), cx);
        };
        self.ask(vec![proposal], async move |session| session.dismiss_proposal(paper, proposal).await, then, cx);
    }

    pub fn take_back(&mut self, paper: Uuid, proposal: Uuid, cx: &mut Context<Self>) {
        let call = async move |session: Session| session.take_back_proposal(paper, proposal).await;
        self.ask(vec![proposal], call, |_, _| {}, cx);
    }

    fn read_again(&mut self, paper: Uuid, cx: &mut Context<Self>) {
        self.ask(vec![paper], async move |session| session.read_paper_again(paper).await, |_, _| {}, cx);
    }

    /// Who can open the letter, and next to it the question whether everybody should.
    fn share_button(&self, paper: Uuid, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = Button::new("share", "Share")
            .icon(Icon::People)
            .kind(Kind::Subtle)
            .folds()
            .busy(self.busy.contains(&paper));
        let this = cx.entity();
        let sharing = this.clone();
        let content = move |_: &mut Window, cx: &mut App| {
            let style = cx.style();
            let this = sharing.clone();
            let share = Button::new("share-now", "Share").primary().on_click(move |_, _, cx| {
                this.update(cx, |this, cx| {
                    this.asks_to_share = false;
                    this.ask(vec![paper], async move |session| session.share_paper(paper).await, |_, _| {}, cx);
                });
            });
            let words = "Everyone at home will be able to open it, including from events in a shared calendar.";
            div()
                .w(px(300.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_strong(&style).child("Share this document?"))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
                .child(div().flex().justify_end().pt(px(4.)).child(share))
        };
        flyout("ask-share", trigger, Anchor::TopRight, content, cx).open(self.asks_to_share).on_open_change(
            move |open, _, cx| {
                this.update(cx, |this, cx| {
                    this.asks_to_share = *open;
                    cx.notify();
                });
            },
        )
    }

    fn ask_to_remove(&mut self, paper: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let remove = move |cx: &mut App| {
            let session = Account::session(cx);
            let answer = online(cx, async move { session.remove_paper(paper).await });
            let this = this.clone();
            cx.spawn(async move |cx| {
                let answer = answer.await;
                let _ = this.update(cx, |this, cx| {
                    match answer {
                        Ok(()) => {
                            if let Loaded::Ready(papers) = &mut this.papers {
                                papers.retain(|other| other.id != paper);
                            }
                        }
                        Err(error) => this.trouble = Some(failure(&error, cx)),
                    }
                    cx.notify();
                });
            })
            .detach();
        };
        let words = "Events and tasks you added from it stay. The original moves to the trash, unless it's shared or \
                     was already in your files.";
        Sure::ask("Remove this document?", words, "Remove", "Cancel", remove, window, cx);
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

    fn list(&self, papers: &[Paper], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let add = Button::icon_only("add-letter", Icon::Add, "Add document")
            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)));
        let on_the_way = self.handing_in.read(cx).on_the_way;
        let (open, done): (Vec<_>, Vec<_>) =
            papers.iter().partition(|paper| paper.waits() || paper.state == PaperState::Reading);
        let part = |name: &'static str, papers: Vec<&Paper>, cx: &mut Context<Self>| {
            let heading = (!papers.is_empty()).then(|| side_heading(name, cx).into_any_element());
            let lines: Vec<_> = papers.into_iter().map(|paper| self.line(paper, cx)).collect();
            heading.into_iter().chain(lines).collect::<Vec<_>>()
        };
        let (open, done) = (part("To review", open, cx), part("Done", done, cx));
        let style = cx.style();
        let sending = (on_the_way > 0).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(10.))
                .child(progress_ring("on-the-way", px(16.), cx))
                .child(div().text_body(&style).child("Uploading"))
        });
        let content = div().size_full().flex().flex_col().child(side_title(PAPERWORK.name, add, window, cx)).child(
            div()
                .id("papers")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(6.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(smooth("on-the-way-to-the-hub").in_gap(px(1.)).children(sending))
                .child(smooth("to-look-at").in_gap(px(1.)).children(open))
                .child(smooth("done").in_gap(px(1.)).children(done)),
        );
        side("papers-list", Edge::Left, LIST_WIDTH, content, cx).into_any_element()
    }

    fn line(&self, paper: &Paper, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = paper.id;
        let is_here = self.selected == Some(id);
        let waiting = paper.proposals.iter().filter(|proposal| proposal.state == ProposalState::Waiting).count();
        let note = match &paper.state {
            PaperState::Reading => "Processing".into(),
            PaperState::Failed { .. } => "Couldn't be read".into(),
            PaperState::Read if paper.sender.is_empty() => capital(&ago(paper.added_at)),
            PaperState::Read => paper.sender.clone(),
        };
        let front = match &paper.state {
            PaperState::Reading => {
                progress_ring(SharedString::from(format!("reading-{id}")), px(18.), cx).into_any_element()
            }
            PaperState::Failed { .. } => Icon::Warning.size(px(18.)).text_color(c.waiting_text).into_any_element(),
            PaperState::Read => LETTER.size(px(18.)).into_any_element(),
        };
        div()
            .id(id)
            .role(gpui_kit::Role::Tab)
            .aria_label(paper.title.clone())
            .aria_selected(is_here)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(7.))
            .map(|this| to_go_to(this, is_here, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
            .right_click_menu({
                let deeds = self.deeds(paper, cx);
                move |_, _| deeds.clone()
            })
            .child(div().flex_none().child(front))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(paper.title.clone()))
                    .child(div().text_caption(&style).truncate().child(note)),
            )
            .when(waiting > 0, |this| this.child(badge(waiting, &style)))
            .into_any_element()
    }

    /// What somebody can do with a letter, over it and in the list.
    fn deeds(
        &self,
        paper: &Paper,
        cx: &Context<Self>,
    ) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>) {
        let options = vec![
            Picked::from("Open original").icon(Icon::File),
            Picked::from("Process again").icon(Icon::Refresh),
            Picked::from("Remove").icon(Icon::Delete).divided(),
        ];
        let (this, original) = (cx.weak_entity(), paper.clone());
        let run = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match index {
                0 => this.open_original(&original, cx),
                1 => this.read_again(original.id, cx),
                _ => this.ask_to_remove(original.id, window, cx),
            });
        };
        (options, run)
    }

    fn toolbar(&self, paper: &Paper, has_room: bool, cx: &mut Context<Self>) -> Toolbar {
        let (icon, words) = if paper.is_shared() {
            (Icon::People, "Visible to everyone at home")
        } else {
            (Icon::Lock, "Visible to you")
        };
        // Narrow windows have no room for it.
        let who = has_room.then(|| {
            let icon = icon.size(px(14.)).flex_none();
            div().flex().items_center().gap(px(6.)).px(px(8.)).text_caption(&cx.style()).child(icon).child(words)
        });
        let share = (!paper.is_shared()).then(|| self.share_button(paper.id, cx).into_any_element());
        let (options, run) = self.deeds(paper, cx);
        let trigger = Button::icon_only("more", Icon::More, "More");
        let more = menu("letter-menu", trigger, Anchor::TopRight, options, run);
        Toolbar::new("")
            .inner()
            .places(PAPERWORK.name)
            .right(div().children(who))
            .right(div().children(share))
            .right(more)
    }

    /// What the letter says, and what to do about it.
    fn decide(&self, paper: &Paper, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = paper.id;
        let written = paper.written.map(|date| date.strftime("%-d %B %Y").to_string());
        let from: Vec<_> =
            [Some(paper.sender.clone()).filter(|sender| !sender.is_empty()), written].into_iter().flatten().collect();
        let head = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_title(&style).child(paper.title.clone()))
            .when(!from.is_empty(), |this| this.child(div().text_caption(&style).child(from.join(", "))))
            .when(!paper.summary.is_empty(), |this| {
                this.child(div().pt(px(4.)).text_body(&style).text_color(c.text_secondary).child(paper.summary.clone()))
            });

        let all = paper.proposals.iter().filter(|proposal| {
            // Those that are on their way still count, so that the button stays as it is until all of them are there.
            // What is in a calendar already is for somebody to look at first.
            self.busy.contains(&proposal.id) || (proposal.state == ProposalState::Waiting && proposal.already.is_none())
        });
        let all: Vec<_> = all.map(|proposal| proposal.id).collect();
        // With the letter in them, because another letter has nothing to glide from.
        let name = |part: &str| SharedString::from(format!("{part}-{id}"));
        let below = match &paper.state {
            PaperState::Reading => div()
                .flex()
                .items_center()
                .gap(px(14.))
                .py(px(20.))
                .child(progress_ring("being-read", px(24.), cx))
                .child(
                    div()
                        .child(div().text_strong(&style).child("Processing document"))
                        .child(div().text_caption(&style).child("You can keep using the app")),
                )
                .into_any_element(),
            PaperState::Failed { reason } => Notice::new(Tone::Caution, "Couldn't read this document")
                .text(reason.clone())
                .child(
                    div().pt(px(8.)).flex().child(
                        Button::new("again", "Try again")
                            .icon(Icon::Refresh)
                            .busy(self.busy.contains(&id))
                            .on_click(cx.listener(move |this, _, _, cx| this.read_again(id, cx))),
                    ),
                )
                .into_any_element(),
            PaperState::Read if paper.proposals.is_empty() => {
                Notice::new(Tone::Success, "Nothing to add").into_any_element()
            }
            PaperState::Read => {
                let count = all.len();
                let busy = all.iter().any(|proposal| self.busy.contains(proposal));
                let add_all = (count > 1 && self.edit.is_none()).then(|| {
                    Button::new("add-all", if count == 2 { "Add both".into() } else { format!("Add all {count}") })
                        .primary()
                        .large()
                        .wide()
                        .icon(Icon::Check)
                        .busy(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.accept(id, &all, cx)))
                });
                // With a button for all of them, the others are quieter.
                let is_only = add_all.is_none();
                let cards = paper.proposals.iter().enumerate().map(|(turn, proposal)| {
                    let card =
                        smooth(name(&format!("card-{}", proposal.id))).child(self.proposal(id, proposal, is_only, cx));
                    let card = div().child(card);
                    card.rise(SharedString::from(format!("proposal-{}", proposal.id)), turn).into_any_element()
                });
                let cards: Vec<_> = cards.collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(smooth(name("all")).in_gap(px(12.)).children(add_all))
                    .children(cards)
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(head)
            .child(smooth(name("trouble")).in_gap(px(18.)).children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words)),
            ))
            .child(smooth(name("below")).in_gap(px(18.)).child(below))
            .into_any_element()
    }

    fn letter(&self, cx: &App) -> AnyElement {
        match &self.sheets {
            Some((paper, sheets)) => sheets.show(cx, |sheets| letter::draw(*paper, sheets, cx)),
            None => div().into_any_element(),
        }
    }

    fn middle(&self, paper: &Paper, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let decide = self.decide(paper, cx);
        let letter = self.letter(cx);
        let id = |name: &str| SharedString::from(format!("{name}-{}", paper.id));
        let column = |name: &str| div().id(id(name)).h_full().overflow_y_scroll().px(px(28.)).pt(px(8.)).pb(px(48.));
        if page_width(window, cx) < px(NARROW) {
            let both = div().flex().flex_col().gap(px(28.)).child(decide).child(letter);
            return column("both").w_full().child(both).into_any_element();
        }
        div()
            .size_full()
            .flex()
            .child(column("letter").flex_1().min_w_0().child(letter))
            .child(column("decide").flex_none().w(px(DECIDE_WIDTH)).pl(px(4.)).child(decide))
            .into_any_element()
    }

    /// What this is good for, while there is nothing yet.
    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let on_the_way = self.handing_in.read(cx).on_the_way > 0;
        let choose = Button::new("choose", "Choose file")
            .primary()
            .large()
            .busy(on_the_way)
            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)));
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(28.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(14.))
                    .max_w(px(460.))
                    .text_center()
                    .child(LETTER.size(px(72.)))
                    .child(div().text_title(&style).child("Turn paperwork into events and tasks"))
                    .child(div().text_body(&style).text_color(c.text_secondary).child(
                        "Add a photo or file of a school note, invoice, invitation or email. The hub finds dates and \
                         tasks, and you choose what to add.",
                    ))
                    .child(div().pt(px(6.)).child(choose))
                    .child(div().text_caption(&style).child("You can also drag files here or paste with Ctrl+V"))
                    .rise("welcome", 0),
            )
            .into_any_element()
    }
}

/// Shows while somebody drags something over the page, that it can be dropped here.
fn drop_here(cx: &App) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    div()
        .absolute()
        .inset_0()
        .p(px(28.))
        .flex()
        .invisible()
        .drag_over::<ExternalPaths>(|this, _, _, _| this.visible())
        .drag_over::<DraggedFiles>(|this, _, _, _| this.visible())
        .child(
            div().relative().flex_1().rounded(px(28.)).child(glass(px(28.))).child(
                div()
                    .relative()
                    .size_full()
                    .rounded(px(28.))
                    .border_2()
                    .border_color(c.selected_border)
                    .bg(c.selected)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(LETTER.size(px(56.)))
                    .child(div().text_title(&style).child("Drop files here"))
                    .child(
                        div()
                            .text_body(&style)
                            .text_color(c.text_secondary)
                            .child("Photos dropped together are treated as pages of one document."),
                    ),
            ),
        )
}

async fn take_back(session: Session, paper: Uuid, proposals: Vec<Uuid>) -> Result<(), Error> {
    for proposal in proposals {
        session.take_back_proposal(paper, proposal).await?;
    }
    Ok(())
}

fn bind_keys(cx: &mut App) {
    struct Bound;
    impl Global for Bound {}
    if !cx.has_global::<Bound>() {
        cx.set_global(Bound);
        let keys = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" };
        cx.bind_keys([KeyBinding::new(keys, Paste, Some(KEYS))]);
    }
}

impl Render for Paperwork {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.handing_in.read(cx).trouble.clone();
        let (list, toolbar, middle) = match &self.papers {
            Loaded::Ready(papers) if !papers.is_empty() => {
                let paper = papers.iter().find(|paper| Some(paper.id) == self.selected).unwrap_or(&papers[0]);
                let list = self.list(papers, window, cx);
                (Some(list), self.toolbar(paper, !list_folds(window, cx), cx), self.middle(paper, window, cx))
            }
            Loaded::Ready(_) => (None, Toolbar::new(PAPERWORK.name), self.welcome(cx)),
            waiting => (None, Toolbar::new(PAPERWORK.name), waiting.show(cx, |_| div().into_any_element())),
        };
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(smooth("handing-in").children(trouble.map(|words| {
                let notice = Notice::new(Tone::Critical, "Couldn't upload this").text(words);
                div().flex_none().px(px(28.)).py(px(8.)).child(notice)
            })))
            .child(div().flex_1().min_h_0().child(middle));
        let page = screen(toolbar.bare(), body, cx);
        let whole = match list {
            Some(list) => with_list(list, page, AfterClick::Goes, window, cx),
            None => page,
        };
        div()
            .id("paperwork")
            .key_context(KEYS)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                this.handing_in.update(cx, |handing_in, cx| handing_in.bring_files(paths, cx));
            }))
            .on_drop(cx.listener(|this, files: &DraggedFiles, _, cx| {
                let files = files.ids.to_vec();
                this.handing_in.update(cx, |handing_in, cx| handing_in.bring(Brought::Known(files), cx));
            }))
            .relative()
            .size_full()
            .child(whole)
            .child(drop_here(cx))
    }
}
