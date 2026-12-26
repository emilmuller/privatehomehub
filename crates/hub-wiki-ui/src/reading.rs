//! One part of a page, to read it and to change single lines of it. What is around the parts is in [`whole`](crate::whole).

use std::{collections::HashMap, sync::Arc};

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyView, App, ClickEvent, Context, Entity, EventEmitter, MouseButton, ScrollAnchor,
    ScrollHandle, SharedString, StyleRefinement, Subscription, Task, WeakEntity, Window, div, px,
};
use hub_app::{
    Account, Loaded, ToShare, can_undo, every_minute, failure, on_any_change, on_change, online, seen_by, seen_by_icon,
    share, words::ago,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        homes::WIKI,
        wiki::{SaveWikiPage, SettleWiki, WikiCard, WikiEdit, WikiLine, WikiPage, WikiSource, with_notes},
        wiki_data::{LiveBlock, Shows, fence, live_values},
    },
};
use hub_elements_ui::{
    links::{is_safe, open_link},
    look, ready, with_figures,
};
use hub_ui::{
    ActiveStyle, Button, Choice, Icon, InView, Kind, Notice, Scrolls, StyledText, Tone, high, menu,
    motion::{Fades, Rise},
    progress_ring, smooth,
};
use uuid::Uuid;

use crate::{
    blocks::{Block, Change, Piece, Target, mark, next_mark, pieces, rewritten, target},
    change::{note, unchanged, undo},
    deeds::part_deeds,
    live,
    sign::sign,
    source::{self, Preview, changed_since},
    words::edited,
};

/// Where somebody wants to go from here.
#[derive(Clone)]
pub enum Leads {
    To(Audience, Uuid),
    Memory(Audience, Uuid),
    /// To a page that somebody has yet to write.
    New(String),
    Edit(Arc<WikiPage>),
    /// The page is not there any more.
    Away,
}

/// Somebody wants to see the earlier versions of this part, or has seen enough of them.
pub struct ShowHistory;

impl EventEmitter<Leads> for Reading {}
impl EventEmitter<ShowHistory> for Reading {}

pub struct Reading {
    pub of: Audience,
    pub id: Uuid,
    /// It is the first part of its page. Any other one says above it who else can see it.
    is_main: bool,
    laid: Loaded<Laid>,
    /// An earlier version, if somebody looks at one.
    then: Option<u32>,
    history: Option<Loaded<Vec<WikiEdit>>>,
    line: Option<LineEdit>,
    /// The hub is working on a change.
    is_busy: bool,
    trouble: Option<SharedString>,
    /// Somebody else changed the same lines, so both are there now.
    is_both: bool,
    scroll: ScrollHandle,
    /// The source that somebody asked for, in the list of them.
    lit: Option<u32>,
    lit_at: ScrollAnchor,
}

/// A page, ready to be drawn.
struct Laid {
    page: Arc<WikiPage>,
    /// What each source is called on the page.
    numbers: Vec<u32>,
    pieces: Vec<Piece>,
    targets: Arc<Vec<Target>>,
    /// By what is written in them, so that nothing flickers when another line changes.
    texts: HashMap<String, Entity<TextViewState>>,
    /// What shows data, in the same way.
    data: live::Blocks,
}

/// A line that somebody is writing.
struct LineEdit {
    what: Edited,
    /// What the line begins with, such as the sign of a list. Nobody has to know about it to write something.
    mark: String,
    text: Entity<TextareaState>,
    /// What it rests on, without what somebody has just taken away.
    sources: Vec<WikiSource>,
    /// Set for a block of data, of which only the query or the program is written then.
    shows: Option<Shows>,
    in_view: InView,
    _typing: Subscription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edited {
    Line(u32),
    /// A new one, behind this one or at the beginning.
    After(Option<u32>),
}

impl Laid {
    fn new(page: WikiPage, before: Option<&Self>, cx: &mut App) -> Self {
        let numbers = source::numbers(&page.sources);
        let (pieces, targets) = pieces(&page, &numbers);
        let mut texts = HashMap::new();
        let blocks = pieces.iter().flat_map(|piece| match piece {
            Piece::Block(block) => std::slice::from_ref(block),
            Piece::Conflict(sides) => sides,
        });
        for block in blocks {
            let known = before.and_then(|before| before.texts.get(&block.markdown)).cloned();
            let text = known.unwrap_or_else(|| cx.new(|cx| TextViewState::markdown(&ready(&block.markdown), cx)));
            texts.insert(block.markdown.clone(), text);
        }
        let data = live::blocks(&page, before.map(|before| &before.data), cx);
        Self { page: Arc::new(page), numbers, pieces, targets: Arc::new(targets), texts, data }
    }

    fn line(&self, number: u32) -> Option<&WikiLine> {
        self.page.lines.iter().find(|line| line.number == number)
    }

    fn source(&self, number: u32) -> Option<&WikiSource> {
        self.page.sources.get((number as usize).checked_sub(1)?)
    }
}

impl Reading {
    /// `scroll` is for the whole page.
    pub fn new(of: Audience, id: Uuid, is_main: bool, scroll: &ScrollHandle, cx: &mut Context<Self>) -> Self {
        on_change(cx, &["wiki", "files", "mail", "entities"], |this, cx| this.load(cx));
        // A value between the words can come from any table. The blocks of data look after themselves.
        on_any_change(cx, |this: &mut Self, cx| match this.laid.ready() {
            Some(laid) if !laid.page.values.is_empty() => this.fetch(cx),
            _ => Task::ready(()),
        });
        every_minute(cx);
        let mut this = Self {
            of,
            id,
            is_main,
            laid: Loaded::Loading,
            then: None,
            history: None,
            line: None,
            is_busy: false,
            trouble: None,
            is_both: false,
            lit: None,
            lit_at: ScrollAnchor::for_handle(scroll.clone()),
            scroll: scroll.clone(),
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.fetch(cx).detach();
        if self.history.is_some() {
            self.load_history(cx);
        }
    }

    fn fetch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let (session, of, id, then) = (Account::session(cx), self.of, self.id, self.then);
        let answer = online(cx, async move {
            let answer = match then {
                Some(version) => session.wiki_page_then(of, id, version).await,
                None => session.wiki_page(of, id).await,
            };
            // Others may see it by now, or not any more, and then it is with them.
            let moved_to = match &answer {
                Err(error) if error.is_not_found() => {
                    session.wiki().await?.into_iter().find(|card| card.id == id && card.of != of).map(|card| card.of)
                }
                _ => None,
            };
            Ok((answer, moved_to))
        });
        cx.spawn(async move |this, cx| {
            let (answer, moved_to) = answer.await.unwrap_or_else(|error| (Err(error), None));
            let _ = this.update(cx, |this, cx| match moved_to {
                Some(of) => cx.emit(Leads::To(of, id)),
                // Somebody may look at another version by now.
                None if this.then == then => this.arrived(answer, cx),
                None => {}
            });
        })
    }

    fn arrived(&mut self, answer: Result<WikiPage, Error>, cx: &mut Context<Self>) {
        match answer {
            Ok(page) => self.show(page, cx),
            Err(error) if error.is_not_found() => cx.emit(Leads::Away),
            Err(error) => {
                let words = failure(&error, cx);
                match self.laid {
                    Loaded::Ready(_) => self.trouble = Some(words),
                    _ => self.laid = Loaded::Failed(words),
                }
            }
        }
        cx.notify();
    }

    fn show(&mut self, page: WikiPage, cx: &mut Context<Self>) {
        if self.laid.ready().is_none_or(|laid| *laid.page != page) {
            self.laid = Loaded::Ready(Laid::new(page, self.laid.ready(), cx));
        }
    }

    fn load_history(&mut self, cx: &mut Context<Self>) {
        let (session, of, id) = (Account::session(cx), self.of, self.id);
        let answer = online(cx, async move { session.wiki_page_history(of, id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if this.history.is_some() {
                    this.history = Some(match answer {
                        Ok(edits) => Loaded::Ready(edits),
                        Err(error) => Loaded::Failed(failure(&error, cx)),
                    });
                    cx.notify();
                }
            })
        })
        .detach();
    }

    pub fn set_main(&mut self, is_main: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_main, is_main) != is_main {
            cx.notify();
        }
    }

    /// The page as it is shown, once it is here.
    pub fn page(&self) -> Option<&Arc<WikiPage>> {
        self.laid.ready().map(|laid| &laid.page)
    }

    pub fn has_history(&self) -> bool {
        self.history.is_some()
    }

    pub fn toggle_history(&mut self, cx: &mut Context<Self>) {
        if self.history.take().is_none() {
            self.history = Some(Loaded::Loading);
            self.load_history(cx);
        } else {
            self.look_at(None, cx);
        }
        cx.notify();
    }

    fn look_at(&mut self, version: Option<u32>, cx: &mut Context<Self>) {
        if self.then != version {
            self.then = version;
            self.line = None;
            self.load(cx);
            cx.notify();
        }
    }

    /// Asks the hub for a change that gives the page back as it is then.
    fn ask<F>(
        &mut self,
        call: impl FnOnce(Session) -> F,
        then: impl FnOnce(&mut Self, &WikiPage, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<(WikiPage, bool), Error>> + Send + 'static,
    {
        if self.is_busy {
            return;
        }
        (self.is_busy, self.trouble) = (true, None);
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok((page, is_both)) => {
                        (this.then, this.is_both) = (None, is_both);
                        then(this, &page, cx);
                        this.show(page, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Changes the page and offers to undo that.
    fn save(&mut self, change: SaveWikiPage, cx: &mut Context<Self>) {
        let Some(before) = self.laid.ready().map(|laid| unchanged(&laid.page)) else { return };
        let call = async move |session: Session| {
            let saved = session.save_wiki_page(&change).await?;
            Ok((saved.page, !saved.both.is_empty()))
        };
        let then = move |this: &mut Self, page: &WikiPage, cx: &mut Context<Self>| {
            this.line = None;
            let after = unchanged(page);
            can_undo(move |session| undo(session, before, after), cx);
        };
        self.ask(call, then, cx);
    }

    fn change(&mut self, change: &Change, cx: &mut Context<Self>) {
        if let Some(laid) = self.laid.ready() {
            let save = SaveWikiPage { text: rewritten(&laid.page, change), ..unchanged(&laid.page) };
            self.save(save, cx);
        }
    }

    fn settle(&mut self, right: u32, wrong: Vec<u32>, cx: &mut Context<Self>) {
        let Some(before) = self.laid.ready().map(|laid| unchanged(&laid.page)) else { return };
        let (of, page) = (self.of, self.id);
        let call = async move |session: Session| {
            let mut last = None;
            // It is another line after every step, and the last one of the page.
            let mut right = right;
            for wrong in wrong {
                let settled = session.settle_in_wiki(&SettleWiki { of, page, right, wrong }).await?;
                right = settled.lines.iter().map(|line| line.number).max().unwrap_or(right);
                last = Some(settled);
            }
            last.map(|page| (page, false)).ok_or(Error::Protocol)
        };
        let then = move |_: &mut Self, page: &WikiPage, cx: &mut Context<Self>| {
            let after = unchanged(page);
            can_undo(move |session| undo(session, before, after), cx);
        };
        self.ask(call, then, cx);
    }

    fn restore(&mut self, version: u32, cx: &mut Context<Self>) {
        let (of, id) = (self.of, self.id);
        let call = async move |session: Session| Ok((session.go_back_in_wiki(of, id, version).await?, false));
        self.ask(call, |_, _, _| {}, cx);
    }

    fn write(&mut self, what: Edited, window: &mut Window, cx: &mut Context<Self>) {
        let line = match what {
            Edited::Line(number) => self.laid.ready().and_then(|laid| laid.line(number)),
            Edited::After(_) => None,
        };
        let data = line.and_then(|line| LiveBlock::read(&line.text));
        let is_code = line.is_some_and(|line| fence(&line.text).is_some());
        let (mark, words) = match (what, line, self.laid.ready()) {
            (Edited::After(after), _, Some(laid)) => (next_mark(&laid.page, after), String::new()),
            (_, Some(line), _) if is_code => {
                (String::new(), data.map_or(line.text.as_str(), |block| block.code).to_owned())
            }
            (_, Some(line), _) => {
                let (mark, words) = mark(&line.text);
                (mark.to_owned(), words.to_owned())
            }
            _ => Default::default(),
        };
        let cites = line.iter().flat_map(|line| &line.sources);
        let sources = cites.filter_map(|cite| self.laid.ready()?.source(cite.source).cloned()).collect();
        let shows = data.map(|block| block.shows);
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, if is_code { 24 } else { 12 })
                .submit_on_enter(!is_code)
                .placeholder("Add a fact")
                .default_value(words)
        });
        text.update(cx, |text, cx| text.focus(window, cx));
        let typing = cx.subscribe(&text, move |this, _, event, cx| match event {
            InputEvent::PressEnter { shift: false, .. } if !is_code => this.write_done(cx),
            _ => cx.notify(),
        });
        self.line = Some(LineEdit { what, mark, text, sources, shows, in_view: InView::default(), _typing: typing });
        cx.notify();
    }

    fn write_done(&mut self, cx: &mut Context<Self>) {
        let (Some(edit), Some(laid)) = (&self.line, self.laid.ready()) else { return };
        // The page may have come again since then, with its sources in another order.
        let mut save = unchanged(&laid.page);
        let notes: Vec<u32> = edit.sources.iter().map(|source| note(&mut save.sources, source.id)).collect();
        let text = edit.text.read(cx).value().trim().to_owned();
        let code = match edit.shows {
            Some(shows) => Some(LiveBlock { shows, code: &text }.written()),
            None => fence(&text).is_some().then(|| text.clone()),
        };
        // What is one line on the page stays one.
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let with = (!text.is_empty()).then(|| {
            if let Some(code) = code {
                return with_notes(&code, notes);
            }
            // Somebody who writes a sign knows what it does.
            let mark = if mark(&text).0.is_empty() { edit.mark.as_str() } else { "" };
            with_notes(&format!("{mark}{text}"), notes)
        });
        let change = match (edit.what, with) {
            (Edited::Line(line), with) => Change::Replace { line, with },
            (Edited::After(after), Some(text)) => Change::Add { after, text },
            (Edited::After(_), None) => {
                self.line = None;
                return cx.notify();
            }
        };
        save.text = rewritten(&laid.page, &change);
        self.save(save, cx);
    }

    fn ask_source(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let then = move |source: WikiSource, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let Some(edit) = &mut this.line else { return };
                if edit.sources.iter().all(|known| known.id != source.id) {
                    edit.sources.push(source);
                }
                cx.notify();
            });
        };
        source::ask(self.of, then, window, cx);
    }

    /// Ticks or unticks something in a list.
    fn tick(&mut self, number: u32, is_done: bool, cx: &mut Context<Self>) {
        let Some(line) = self.laid.ready().and_then(|laid| laid.line(number)) else { return };
        let (from, to) = if is_done { ("[ ]", "[x]") } else { ("[x]", "[ ]") };
        let text = line.text.replacen(&from.to_uppercase(), from, 1).replacen(from, to, 1);
        let with = with_notes(&text, line.sources.iter().map(|cite| cite.source));
        self.change(&Change::Replace { line: number, with: Some(with) }, cx);
    }

    fn follow(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Page(of, id) => cx.emit(Leads::To(*of, *id)),
            Target::NewPage(name) => cx.emit(Leads::New(name.clone())),
            Target::Source { number, .. } => self.open_source(*number, window, cx),
            Target::Value { asks, .. } => {
                let has_it = |line: &&WikiLine| live_values(&line.text).iter().any(|(_, other)| other == asks);
                let line = self.laid.ready().and_then(|laid| laid.page.lines.iter().find(has_it));
                if let Some(number) = line.map(|line| line.number).filter(|_| self.is_current() && !self.is_busy) {
                    self.write(Edited::Line(number), window, cx);
                }
            }
        }
    }

    /// Opens a source where it is. What there is only in the wiki is shown there: a memory among the others, and what
    /// somebody wrote here themselves in the list of sources.
    fn open_source(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.laid.ready().and_then(|laid| laid.source(number)) else { return };
        if let Some(go) = source::way(source, cx) {
            window.defer(cx, move |window, cx| go(window, cx));
        } else if source.kind == "memo" {
            cx.emit(Leads::Memory(self.of, source.id));
        } else {
            self.lit = Some(number);
            self.lit_at.scroll_to(window, cx);
            cx.notify();
        }
    }

    /// Nobody looks at an earlier version.
    pub fn is_current(&self) -> bool {
        self.then.is_none()
    }

    fn text(&self, laid: &Laid, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        if let Some(data) = block.data.as_ref().and_then(|data| laid.data.get(data)) {
            return div().py(px(4.)).child(data.clone()).into_any_element();
        }
        self.words(laid, block, cx)
    }

    fn words(&self, laid: &Laid, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let Some(state) = laid.texts.get(&block.markdown) else { return div().into_any_element() };
        let this: WeakEntity<Self> = cx.weak_entity();
        let targets = laid.targets.clone();
        let on_link = move |url: &SharedString, click: &ClickEvent, window: &mut Window, cx: &mut App| match target(
            url, &targets,
        ) {
            Some(target) => drop(this.update(cx, |this, cx| this.follow(target, window, cx))),
            None => open_link(url, click, cx),
        };
        let links = laid.targets.clone();
        let (targets, page) = (laid.targets.clone(), laid.page.clone());
        let tooltip = move |url: &SharedString, window: &mut Window, cx: &mut App| -> AnyView {
            let words: SharedString = match target(url, &targets) {
                Some(Target::Source { number, quote, changed }) => {
                    if let Some(source) = (*number as usize).checked_sub(1).and_then(|at| page.sources.get(at)) {
                        return cx.new(|_| Preview::new(source.clone(), quote.clone(), *changed)).into();
                    }
                    "Source".into()
                }
                Some(Target::Page(..)) => "Open page".into(),
                Some(Target::NewPage(_)) => "This page doesn't exist yet. Click to create it.".into(),
                Some(Target::Value { problem: Some(problem), .. }) => problem.clone().into(),
                Some(Target::Value { asks, .. }) => format!("Live value: {asks}").into(),
                None => url.clone(),
            };
            Tooltip::new(words).build(window, cx)
        };
        let (this, lines, markdown) = (cx.weak_entity(), block.lines.clone(), block.markdown.clone());
        let is_current = self.is_current();
        let ink =
            if block.heading.is_some_and(|level| level > 3) { style.colors.text_secondary } else { style.colors.text };
        with_figures(TextView::new(state))
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_reading(&style)
            .text_color(ink)
            .list_style(StyleRefinement::default().text_color(style.colors.text_tertiary))
            .link(move |link, _| (target(&link.url, &links).is_some() || is_safe(&link.url)).then(|| link.clone()))
            .on_link_click(on_link)
            .link_tooltip(tooltip)
            .when(is_current, |text| {
                text.on_task_toggle(move |event, _, cx| {
                    let above = markdown.get(..event.marker_range().start).unwrap_or_default();
                    if let Some(line) = lines.get(above.matches('\n').count()) {
                        let _ = this.update(cx, |this, cx| this.tick(*line, event.checked(), cx));
                    }
                })
            })
            .into_any_element()
    }

    /// A piece of the page, with what can be done to it next to it as soon as the pointer is there.
    fn block(&self, laid: &Laid, block: &Block, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let above = match block.heading {
            _ if is_first => 0.,
            Some(1 | 2) => 26.,
            Some(_) => 18.,
            None if block.gap => 14.,
            None => 5.,
        };
        let whole = div().pt(px(above));
        if let [line] = block.lines[..]
            && let Some(edit) = self.line.as_ref().filter(|edit| edit.what == Edited::Line(line))
        {
            return whole.child(self.writing(edit, cx)).into_any_element();
        }
        let style = cx.style();
        let last = block.lines.last().copied();
        let lines = || block.lines.iter().filter_map(|number| laid.line(*number));
        let name = SharedString::from(format!("line-{}", last.unwrap_or_default()));
        let is_private = self.of == Audience::Private && lines().any(|line| line.private);
        let notes = lines().flat_map(|line| &line.sources).any(|cite| cite.changed).then(|| changed_since(cx));
        let tools = (self.is_current() && !self.is_busy && self.line.is_none()).then(|| self.tools(&name, block, cx));
        let text = div()
            .group(name.clone())
            .relative()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.text(laid, block, cx))
                    .children(notes.map(|notes| div().pt(px(2.)).child(notes))),
            )
            .when(is_private, |this| {
                let hint = "Your assistant doesn't use this in shared chats";
                this.child(
                    div()
                        .id("private")
                        .flex_none()
                        .pt(px(5.))
                        .child(Icon::Lock.size(px(13.)).text_color(style.colors.text_tertiary))
                        .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx)),
                )
            })
            .children(tools);
        let added = self.line.as_ref().filter(|edit| last.is_some() && edit.what == Edited::After(last));
        whole.child(text).children(added.map(|edit| div().pt(px(5.)).child(self.writing(edit, cx)))).into_any_element()
    }

    fn tools(&self, name: &SharedString, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let only = if let [line] = block.lines[..] { Some(line) } else { None };
        let last = block.lines.last().copied();
        let edit = Button::icon_only("edit-line", Icon::Edit, "Edit").small().on_click(cx.listener(
            move |this, _, window, cx| match (only, this.laid.ready()) {
                (Some(line), _) => this.write(Edited::Line(line), window, cx),
                // A table or a list with more under its items is easier to change as a whole.
                (None, Some(laid)) => cx.emit(Leads::Edit(laid.page.clone())),
                _ => {}
            },
        ));
        let add = Button::icon_only("add-below", Icon::Add, "Add below")
            .small()
            .on_click(cx.listener(move |this, _, window, cx| this.write(Edited::After(last), window, cx)));
        let change = only.filter(|_| block.data.is_some()).map(|line| {
            Button::icon_only("change-data", Icon::Assistant, "Change with assistant").small().on_click(cx.listener(
                move |this, _, window, cx| {
                    let Some(page) = this.laid.ready().map(|laid| laid.page.clone()) else { return };
                    live::change(&page, line, window, cx);
                },
            ))
        });
        let remove = only.map(|line| {
            Button::icon_only("remove-line", Icon::Delete, "Delete line")
                .small()
                .on_click(cx.listener(move |this, _, _, cx| this.change(&Change::Replace { line, with: None }, cx)))
        });
        // What is written in the corner of a table can be read all the same.
        let above = if block.data.is_some() { -20. } else { -4. };
        div()
            .absolute()
            .top(px(above))
            .right(px(0.))
            .flex()
            .p(px(2.))
            .rounded(px(8.))
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .shadow_sm()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .opacity(0.)
            .group_hover(name.clone(), |this| this.opacity(1.))
            // They reach over the edge, where the pointer would be on the block before this one.
            .occlude()
            .hover(|this| this.opacity(1.))
            .children(change)
            .child(edit)
            .child(add)
            .children(remove)
            .into_any_element()
    }

    /// The field for a line, with the sources that stay behind it.
    fn writing(&self, edit: &LineEdit, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let sources: Vec<AnyElement> = edit
            .sources
            .iter()
            .enumerate()
            .map(|(at, source)| {
                let id = source.id;
                let chip = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .max_w(px(260.))
                    .h(high(24.))
                    .pl(px(8.))
                    .pr(px(2.))
                    .rounded(px(7.))
                    .bg(c.subtle_pressed)
                    .text_caption(&style)
                    .child(source::icon(source).size(px(13.)).flex_none())
                    .child(div().min_w_0().truncate().child(source::title(source)))
                    .child(Button::icon_only(("without", at), Icon::Close, "Remove source").small().on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(edit) = &mut this.line {
                                edit.sources.retain(|other| other.id != id);
                                cx.notify();
                            }
                        }),
                    ));
                chip.into_any_element()
            })
            .collect();
        let add_source = Button::new("add-source", "Add source")
            .icon(Icon::Add)
            .kind(Kind::Subtle)
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.ask_source(window, cx)));
        let is_code = edit.shows.is_some() || fence(edit.text.read(cx).value().trim()).is_some();
        let field = Textarea::new(&edit.text).appearance(false).px(px(0.)).py(px(0.)).aria_label("Text");
        let field = if is_code { field.text_code(&style) } else { field.text_reading(&style) };
        let this = cx.weak_entity();
        // A program says itself how it looks.
        let is_query = LiveBlock { shows: Shows::Table, code: &edit.text.read(cx).value() }.is_query();
        let shows = edit.shows.filter(|_| is_query).map(|shows| {
            let selected = Shows::ALL.iter().position(|other| *other == shows);
            Choice::new("shown-as", live::choices(), selected).width(px(170.)).on_pick(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(edit) = &mut this.line {
                        edit.shows = Shows::ALL.get(index).copied();
                    }
                    cx.notify();
                });
            })
        });
        let cancel = Button::cancel("cancel-line").kind(Kind::Subtle).small();
        let cancel = cancel.on_click(cx.listener(|this, _, _, cx| {
            this.line = None;
            cx.notify();
        }));
        let done = if matches!(edit.what, Edited::Line(_)) { "Save" } else { "Add" };
        // A line that has no words any more goes away, but there is nothing to add without any.
        let is_nothing = matches!(edit.what, Edited::After(_)) && edit.text.read(cx).value().trim().is_empty();
        let done = Button::new("save-line", done).primary().small().busy(self.is_busy).disabled(is_nothing);
        let done = done.on_click(cx.listener(|this, _, _, cx| this.write_done(cx)));
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(10.))
            .bg(c.field_focused)
            .border_1()
            .border_color(c.accent)
            .child(edit.in_view.mark(&self.scroll))
            .child(field)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .children(shows)
                            .children(sources)
                            .child(add_source),
                    )
                    .child(div().flex_none().flex().gap(px(6.)).child(cancel).child(done)),
            )
            .rise("writing", 0)
            .into_any_element()
    }

    /// Facts that contradict each other, for somebody who knows which one is right.
    fn conflict(&self, laid: &Laid, sides: &[Block], is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let all: Vec<u32> = sides.iter().flat_map(|side| side.lines.iter().copied()).collect();
        let rows: Vec<AnyElement> = sides
            .iter()
            .filter_map(|side| {
                let line = laid.line(*side.lines.first()?)?;
                let (right, wrong) = (line.number, all.iter().copied().filter(|other| *other != line.number).collect());
                let wrong: Vec<u32> = wrong;
                let keep = Button::new(("keep", right as usize), "Keep this")
                    .busy(self.is_busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.settle(right, wrong.clone(), cx)));
                let row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(c.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .child(self.text(laid, side, cx))
                            .child(div().text_caption(&style).child(known_from(laid, line))),
                    )
                    .when(self.is_current(), |this| this.child(keep));
                Some(row.into_any_element())
            })
            .collect();
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(9.))
            .text_strong(&style)
            .text_color(c.waiting_text)
            .child(Icon::Warning.size(px(15.)))
            .child("Conflicting information");
        div()
            .pt(px(if is_first { 0. } else { 12. }))
            .pb(px(6.))
            .child(
                div()
                    .rounded(style.metrics.card_radius)
                    .border_1()
                    .border_color(c.waiting_text.opacity(0.3))
                    .bg(c.waiting_background)
                    .overflow_hidden()
                    .child(head)
                    .children(rows),
            )
            .into_any_element()
    }

    fn sources(&self, laid: &Laid, cx: &mut Context<Self>) -> Option<AnyElement> {
        if laid.page.sources.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let lit = self.lit.and_then(|lit| laid.numbers.get(lit as usize - 1));
        let rows: Vec<AnyElement> = laid
            .page
            .sources
            .iter()
            .zip(&laid.numbers)
            .enumerate()
            .filter(|(at, (_, number))| !laid.numbers[..*at].contains(number))
            .map(|(at, (source, shown))| {
                let number = at as u32 + 1;
                let leads = source.kind == "memo" || source::way(source, cx).is_some();
                let row = div()
                    .id(("source", at))
                    .when(lit == Some(shown), |this| this.anchor_scroll(Some(self.lit_at.clone())).bg(c.selected))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(9.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(18.))
                            .text_right()
                            .text_caption(&style)
                            .text_color(c.text_tertiary)
                            .child(SharedString::from(shown.to_string())),
                    )
                    .child(source::icon(source).size(px(17.)).flex_none().text_color(c.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).truncate().child(source::title(source)))
                            .child(div().text_caption(&style).truncate().child(source::details(source))),
                    );
                row.when(leads, |this| {
                    this.cursor_pointer()
                        .hover(|this| this.bg(c.subtle_hover))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_source(number, window, cx)))
                        .child(Icon::ChevronRight.size(px(13.)).flex_none().text_color(c.text_tertiary))
                })
                .into_any_element()
            })
            .collect();
        Some(section("Sources", div().mx(px(-10.)).children(rows), cx))
    }

    fn linked_from(&self, laid: &Laid, cx: &mut Context<Self>) -> Option<AnyElement> {
        if laid.page.linked_from.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let pages: Vec<AnyElement> = laid
            .page
            .linked_from
            .iter()
            .map(|card| {
                let (of, id) = (card.of, card.id);
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(high(30.))
                    .px(px(11.))
                    .rounded(px(9.))
                    .bg(c.subtle_hover)
                    .hover(|this| this.bg(c.subtle_pressed))
                    .cursor_pointer()
                    .text_body(&style)
                    .child(sign(card, px(16.), cx))
                    .child(card.name.clone())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))))
                    .into_any_element()
            })
            .collect();
        Some(section("Linked from", div().flex().flex_wrap().gap(px(8.)).pt(px(2.)).children(pages), cx))
    }

    /// Who can see it, and who changed it last.
    fn facts(&self, card: &WikiCard, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let quiet = |icon: Icon, words: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .child(icon.size(px(13.)).flex_none().text_color(c.text_tertiary))
                .child(words)
        };
        let changed = edited(card.changed_by.as_deref(), card.changed_at);
        let by = if card.changed_by.is_some() { Icon::Edit } else { Icon::Assistant };
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .child(
                quiet(seen_by_icon(card.of), format!("Visible to: {}", seen_by(card.of, cx)).into())
                    .id("visible-to")
                    .cursor_pointer()
                    .when(!self.is_main, |this| this.text_strong(&style).text_color(c.text))
                    .hover(|this| this.text_color(c.accent_text))
                    .on_click(cx.listener(|this, _, window, cx| this.share(window, cx))),
            )
            .when(self.is_current(), |this| this.child(quiet(by, changed.into())))
            .when(card.always, |this| this.child(quiet(Icon::Named("pin"), "Used in every conversation".into())))
    }

    fn head(&self, laid: &Laid, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let card = &laid.page.card;
        let about = (!card.about.is_empty())
            .then(|| div().text_reading(&style).text_color(c.text_secondary).child(card.about.clone()));
        if !self.is_main {
            let line = div()
                .flex()
                .items_start()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().pt(px(6.)).child(self.facts(card, cx)))
                .child(self.actions(&laid.page, cx));
            return div().flex().flex_col().gap(px(6.)).pb(px(14.)).child(line).children(about).into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pb(px(18.))
            .mb(px(20.))
            .border_b_1()
            .border_color(c.divider)
            .child(div().pb(px(8.)).child(sign(card, px(56.), cx)))
            .child(div().text_title(&style).child(card.name.clone()))
            .children(about)
            .child(div().pt(px(4.)).child(self.facts(card, cx)))
            .into_any_element()
    }

    /// What can be done with a part that is not the first. For the first one, the toolbar has it.
    fn actions(&self, page: &Arc<WikiPage>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let show_history = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |_, cx| cx.emit(ShowHistory));
        };
        let (options, run) = part_deeds(&page.card, show_history);
        let trigger = Button::icon_only("part-more", Icon::More, "More").small();
        let page = page.clone();
        let edit = Button::icon_only("edit-part", Icon::Edit, "Edit")
            .small()
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::Edit(page.clone()))));
        div().flex().flex_none().gap(px(2.)).when(self.is_current(), |this| this.child(edit)).child(menu(
            "part-menu",
            trigger,
            Anchor::TopRight,
            options,
            run,
        ))
    }

    pub fn share(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(laid) = self.laid.ready() {
            share(ToShare::new(WIKI, self.id, laid.page.card.name.clone()), window, cx);
        }
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let laid = match &self.laid {
            Loaded::Ready(laid) => laid,
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                let above = if self.is_main { 54. } else { 0. };
                return div().flex().justify_center().pt(px(above)).child(ring).into_any_element();
            }
            Loaded::Failed(words) => {
                let notice = Notice::new(Tone::Critical, "Couldn't load this page").text(words.clone());
                return notice.into_any_element();
            }
        };
        let notices = [
            self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Couldn't save").text(words)),
            self.is_both.then(|| {
                Notice::new(Tone::Caution, "Someone else changed the same text")
                    .text("Both versions are on the page. Choose which one to keep.")
            }),
        ];
        let then = self.then.map(|version| {
            let edits = self.history.as_ref().and_then(Loaded::ready);
            let edit = edits.and_then(|edits| edits.iter().find(|edit| edit.version == version));
            let when =
                edit.map_or_else(|| format!("Version {version}"), |edit| format!("Version from {}", ago(edit.at)));
            Notice::new(Tone::Info, when).child(
                div()
                    .flex()
                    .gap(px(8.))
                    .pt(px(8.))
                    .child(
                        Button::new("restore", "Restore this version")
                            .primary()
                            .busy(self.is_busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.restore(version, cx))),
                    )
                    .child(
                        Button::new("current", "Show current version")
                            .on_click(cx.listener(|this, _, _, cx| this.look_at(None, cx))),
                    ),
            )
        });
        let notices: Vec<AnyElement> =
            notices.into_iter().flatten().chain(then).map(IntoElement::into_any_element).collect();
        let pieces: Vec<AnyElement> = laid
            .pieces
            .iter()
            .enumerate()
            .map(|(at, piece)| match piece {
                Piece::Block(block) => self.block(laid, block, at == 0, cx),
                Piece::Conflict(sides) => self.conflict(laid, sides, at == 0, cx),
            })
            .collect();
        let last = laid.page.lines.last().map(|line| line.number);
        let add = (self.is_current() && self.line.is_none()).then(|| {
            let add = Button::new("add-line", "Add a fact")
                .icon(Icon::Add)
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _, window, cx| this.write(Edited::After(last), window, cx)));
            div().flex().ml(px(-10.)).pt(px(10.)).child(add)
        });
        div()
            .w_full()
            .child(smooth("notices").children(
                (!notices.is_empty()).then(|| div().flex().flex_col().gap(px(10.)).pb(px(18.)).children(notices)),
            ))
            .child(self.head(laid, cx))
            .children(pieces)
            .children(add)
            .children(self.sources(laid, cx))
            .children(self.linked_from(laid, cx))
            .shown("page-text", !self.is_busy || self.line.is_some())
            .into_any_element()
    }

    /// The earlier versions, for beside the page.
    pub fn versions(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let edits = self.history.as_ref().map(|history| {
            history.show(cx, |edits| {
                let rows: Vec<AnyElement> = edits
                    .iter()
                    .enumerate()
                    .map(|(at, edit)| {
                        let version = (at > 0).then_some(edit.version);
                        let is_shown = self.then == version;
                        let who = edit.by.clone().unwrap_or_else(|| "Automatic".into());
                        let why = if edit.why.is_empty() { None } else { Some(edit.why.clone()) };
                        div()
                            .id(("version", edit.version as usize))
                            .px(px(12.))
                            .py(px(9.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .map(|this| match is_shown {
                                true => this.bg(c.selected),
                                false => this.hover(|this| this.bg(c.subtle_hover)),
                            })
                            .child(div().text_body(&style).child(hub_app::words::capital(&ago(edit.at))))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_caption(&style)
                                    .child(
                                        if edit.by.is_some() { Icon::Person } else { Icon::Assistant }
                                            .size(px(12.))
                                            .flex_none(),
                                    )
                                    .child(who),
                            )
                            .children(why.map(|why| div().text_caption(&style).child(why)))
                            .on_click(cx.listener(move |this, _, _, cx| this.look_at(version, cx)))
                            .into_any_element()
                    })
                    .collect();
                div().flex().flex_col().gap(px(2.)).children(rows).into_any_element()
            })
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(c.divider)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(20.))
                    .pr(px(8.))
                    .h(high(44.))
                    .child(div().flex_1().text_strong(&style).child("Version history"))
                    .child(
                        Button::icon_only("close-history", Icon::Close, "Close")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ShowHistory))),
                    ),
            )
            .child(div().id("versions").flex_1().min_h_0().scrolls().px(px(8.)).pb(px(12.)).children(edits))
            .into_any_element()
    }
}

/// What a line rests on, in short. That is what tells somebody which of two is right.
fn known_from(laid: &Laid, line: &WikiLine) -> SharedString {
    match line.sources.first().and_then(|cite| laid.source(cite.source)) {
        Some(source) => format!("{} · {}", source::title(source), source::details(source)).into(),
        None => edited(line.by.as_deref(), line.at).into(),
    }
}

fn section(title: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .mt(px(30.))
        .pt(px(16.))
        .border_t_1()
        .border_color(style.colors.divider)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_strong(&style).child(title))
        .child(content)
        .into_any_element()
}

impl Render for Reading {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.body(cx);
        if self.is_main {
            return div().w_full().child(body);
        }
        let style = cx.style();
        let c = &style.colors;
        // Its text begins right below that of the first part.
        const SIDE: f32 = 20.;
        div().w_full().pt(px(34.)).child(
            div()
                .mx(px(-SIDE))
                .px(px(SIDE))
                .pt(px(14.))
                .pb(px(20.))
                .rounded(style.metrics.card_radius)
                .bg(c.card)
                .border_1()
                .border_color(c.card_border)
                .child(body),
        )
    }
}
