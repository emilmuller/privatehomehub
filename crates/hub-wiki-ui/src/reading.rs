//! One part of a page, to read it and to change single lines of it. What is around the parts is in [`whole`](crate::whole).

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::Arc,
};

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, EventEmitter, ExternalPaths, ImageSource,
    MouseButton, ScrollAnchor, ScrollHandle, SharedString, StyleRefinement, Subscription, Task, WeakEntity, Window,
    div, px,
};
use hub_app::{
    AccessChip, Account, AskHub, DraggedFiles, Loaded, ask_where_to, did_not_work, every_minute, failure,
    on_any_change, on_change, online, open,
    words::{ago, capital, many, size},
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        search::Named,
        skills::INCLUDED,
        wiki::{
            AppliesTo, SaveWikiPage, SaveWithPictures, WikiCard, WikiEdit, WikiFileCopy, WikiLine, WikiPage,
            WikiSource, pictures_in,
        },
        wiki_data::{LiveBlock, Shows, live_values},
    },
};
use hub_elements_ui::{
    links::{is_safe, open_link},
    look, ready, with_figures,
};
use hub_fields_ui::Details;
use hub_ui::{
    ActiveStyle, Button, Card, Choice, CopyButton, FileIcon, FormGroup, Icon, InView, Kind, Notice, Picked, Reachable,
    Scrolls, StyledText, Tone, form_words, high, menu, motion::Appears, progress_ring, region, smooth,
};
use hub_views::{
    wiki::{
        Block, Piece, Target,
        detail::detail,
        edited,
        edits::besides,
        known_from, linked_file, picture, pieces, target,
        writing::{self, Place, Writing, line, said_anew, ticked},
    },
    wiki_sources::{details, numbers, title},
};
use jiff::{ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    deeds::{can_undo_change, part_deeds, use_skill},
    guide::Told,
    live,
    pictures::{Shown, Writes, drop_files, drop_from_hub, paste, with_pictures},
    source::{self, Preview, changed_since},
};

const NOT_IN_SHARED_CHATS: &str = "Your assistant doesn't use this in shared chats";

/// What a skill is written in, wherever it goes.
pub const SKILL_FILE: &str = "SKILL.md";

/// Where somebody wants to go from here.
#[derive(Clone)]
pub enum Leads {
    To(Audience, Uuid),
    Memory(Audience, Uuid),
    Tables,
    /// By its name in the database.
    Table(String),
    /// To a page that somebody has yet to write.
    New(String),
    Edit(Arc<WikiPage>),
    /// To the list with the page, because it is not there any more or somebody goes back.
    Away,
}

/// Somebody wants to see the earlier versions of this part, or has seen enough of them.
pub struct ShowHistory;

impl Writes for Reading {
    fn writes(&mut self) -> Option<(Entity<TextareaState>, &mut Vec<WikiFileCopy>)> {
        self.line.as_mut().map(|edit| (edit.text.clone(), &mut edit.pictures))
    }

    fn has_trouble(&mut self, words: SharedString) {
        self.trouble = Some(words);
    }
}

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
    /// The person or thing with the name of the page, whose fields stand below what is written.
    about: Option<(String, Entity<Details>)>,
    line: Option<LineEdit>,
    /// The hub is working on a change.
    is_busy: bool,
    trouble: Option<SharedString>,
    /// Somebody else changed the same lines, so both are there now.
    is_both: bool,
    scroll: ScrollHandle,
    /// What somebody has opened below the text.
    unfolded: Option<Below>,
    /// The source that somebody asked for, in the list of them.
    lit: Option<u32>,
    /// What somebody wrote here themselves, while the page is shown as it was then.
    written: Option<Written>,
    lit_at: ScrollAnchor,
    /// The pictures in the text, as far as they are here.
    pictures: Shown,
}

/// What is about the text and not in it. It stands below the text, and only its name until somebody wants it.
#[derive(Clone, Copy, PartialEq)]
enum Below {
    Sources,
    Links,
}

/// Lines that came with one version of the page.
struct Written {
    source: Uuid,
    is_in_view: bool,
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
    /// Whether the assistant may use some of the lines in shared chats and others not, so that each has to say so.
    is_mixed: bool,
}

/// A line that somebody is writing.
struct LineEdit {
    /// Without the sources that they have just taken away.
    writing: Writing,
    text: Entity<TextareaState>,
    /// Those that are new in it.
    pictures: Vec<WikiFileCopy>,
    in_view: InView,
    _typing: Subscription,
}

impl Laid {
    fn new(page: WikiPage, before: Option<&Self>, cx: &mut App) -> Self {
        let numbers = numbers(&page.sources, &TimeZone::system());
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
        let is_mixed = page.lines.iter().any(|line| line.private) && !page.lines.iter().all(|line| line.private);
        Self { page: Arc::new(page), numbers, pieces, targets: Arc::new(targets), texts, data, is_mixed }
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
            about: None,
            line: None,
            is_busy: false,
            trouble: None,
            is_both: false,
            unfolded: None,
            lit: None,
            written: None,
            lit_at: ScrollAnchor::for_handle(scroll.clone()),
            pictures: Shown::default(),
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
            Ok(page) => {
                self.look_for_thing(&page, cx);
                self.show(page, cx);
            }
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
            self.bring_pictures(&page, cx);
            self.laid = Loaded::Ready(Laid::new(page, self.laid.ready(), cx));
        }
    }

    fn bring_pictures(&self, page: &WikiPage, cx: &mut Context<Self>) {
        for path in self.pictures.missing(page) {
            let (session, of, id, version, asked) = (Account::session(cx), self.of, self.id, self.then, path.clone());
            cx.ask(async move { session.wiki_file(of, id, &asked, version).await }, |this, answer, cx| {
                // Without an answer, its words stand there.
                if let Ok(content) = answer {
                    this.pictures.add(path, content);
                    cx.notify();
                }
            })
            .detach();
        }
    }

    /// The fields of what the page is about, unless a block on the page shows it already.
    fn fields(&self, laid: &Laid) -> Option<AnyElement> {
        let (name, details) = self.about.as_ref()?;
        let shows_it = |line: &WikiLine| LiveBlock::read(&line.text).is_some() && line.text.contains(name.as_str());
        let is_there = self.is_current() && !laid.page.lines.iter().any(shows_it);
        is_there.then(|| div().pt(px(28.)).child(details.clone()).into_any_element())
    }

    /// Finds what the page is about in the databases. If several things have this name, nobody can tell which one it is.
    fn look_for_thing(&mut self, page: &WikiPage, cx: &mut Context<Self>) {
        let name = page.card.name.clone();
        if !self.is_main || self.about.as_ref().is_some_and(|(known, _)| *known == name) {
            return;
        }
        self.about = None;
        if page.card.applies_to.is_some() {
            return;
        }
        let (session, wanted) = (Account::session(cx), name.clone());
        let found = online(cx, async move { session.things_called(&wanted).await });
        cx.spawn(async move |this, cx| {
            // Without an answer, the page is what is written on it.
            let found = found.await.unwrap_or_default();
            let [thing] = &found[..] else { return };
            let (id, title) = (thing.id, thing.name.clone());
            let _ = this.update(cx, |this, cx| {
                if this.page().is_some_and(|page| page.card.name == name) {
                    this.about = Some((name, cx.new(|cx| Details::new(id, title, cx))));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_history(&mut self, cx: &mut Context<Self>) {
        let (session, of, id) = (Account::session(cx), self.of, self.id);
        cx.ask(async move { session.wiki_page_history(of, id).await }, |this, answer, cx| {
            if this.history.is_some() {
                this.history = Some(match answer {
                    Ok(edits) => Loaded::Ready(edits),
                    Err(error) => Loaded::Failed(failure(&error, cx)),
                });
                cx.notify();
            }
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
        self.written = None;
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
        cx.ask(call(Account::session(cx)), |this, answer, cx| {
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
        .detach();
        cx.notify();
    }

    /// Changes the page and offers to undo that.
    fn save(&mut self, change: SaveWikiPage, cx: &mut Context<Self>) {
        self.save_with(with_pictures(change, Vec::new()), cx);
    }

    fn save_with(&mut self, change: SaveWithPictures, cx: &mut Context<Self>) {
        let call = async move |session: Session| {
            let saved = session.save_wiki_page_with(&change).await?;
            Ok((saved.page, !saved.both.is_empty()))
        };
        self.change(call, |this| this.line = None, cx);
    }

    /// The same for anything else that the hub does with the page.
    fn change<F>(
        &mut self,
        call: impl FnOnce(Session) -> F,
        then: impl FnOnce(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<(WikiPage, bool), Error>> + Send + 'static,
    {
        let Some(before) = self.laid.ready().map(|laid| laid.page.unchanged()) else { return };
        let then = move |this: &mut Self, page: &WikiPage, cx: &mut Context<Self>| {
            then(this);
            can_undo_change(before, page.unchanged(), cx);
        };
        self.ask(call, then, cx);
    }

    fn settle(&mut self, right: u32, wrong: Vec<u32>, cx: &mut Context<Self>) {
        let (of, page) = (self.of, self.id);
        let call =
            async move |session: Session| Ok((session.settle_all_in_wiki(of, page, right, &wrong).await?, false));
        self.change(call, |_| {}, cx);
    }

    fn restore(&mut self, version: u32, cx: &mut Context<Self>) {
        let (of, id) = (self.of, self.id);
        let call = async move |session: Session| Ok((session.go_back_in_wiki(of, id, version).await?, false));
        self.ask(call, |_, _, _| {}, cx);
    }

    fn write(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some(laid) = self.laid.ready() else { return };
        let mut writing = Writing::begin(&laid.page, place);
        let (words, is_code) = (std::mem::take(&mut writing.words), writing.is_code);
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
        self.line = Some(LineEdit { writing, text, pictures: Vec::new(), in_view: InView::default(), _typing: typing });
        cx.notify();
    }

    fn write_done(&mut self, cx: &mut Context<Self>) {
        let (Some(edit), Some(laid)) = (&self.line, self.laid.ready()) else { return };
        match edit.writing.done(&laid.page, &edit.text.read(cx).value()) {
            Some(save) => self.save_with(with_pictures(save, edit.pictures.clone()), cx),
            None => {
                self.line = None;
                cx.notify();
            }
        }
    }

    fn ask_source(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let then = move |source: WikiSource, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let Some(edit) = &mut this.line else { return };
                if edit.writing.sources.iter().all(|known| known.id != source.id) {
                    edit.writing.sources.push(source);
                }
                cx.notify();
            });
        };
        source::ask(self.of, then, window, cx);
    }

    fn remove(&mut self, number: u32, cx: &mut Context<Self>) {
        if let Some(save) = self.laid.ready().and_then(|laid| said_anew(&laid.page, number, None)) {
            self.save(save, cx);
        }
    }

    /// Ticks or unticks something in a list.
    fn tick(&mut self, number: u32, is_done: bool, cx: &mut Context<Self>) {
        if let Some(save) = self.laid.ready().and_then(|laid| ticked(&laid.page, number, is_done)) {
            self.save(save, cx);
        }
    }

    fn follow(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Page(of, id) => cx.emit(Leads::To(*of, *id)),
            Target::NewPage(name) => cx.emit(Leads::New(name.clone())),
            Target::Source { number, quote, .. } => self.open_source(*number, quote, window, cx),
            Target::Value { asks, .. } => {
                let has_it = |line: &&WikiLine| live_values(&line.text).iter().any(|(_, other)| other == asks);
                let line = self.laid.ready().and_then(|laid| laid.page.lines.iter().find(has_it));
                if let Some(number) = line.map(|line| line.number).filter(|_| self.is_current() && !self.is_busy) {
                    self.write(Place::Line(number), window, cx);
                }
            }
        }
    }

    /// Opens a source where it is. What there is only in the wiki is shown there: a memory among the others, and what
    /// somebody wrote here themselves in the list of sources.
    fn open_source(&mut self, number: u32, quote: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.laid.ready().and_then(|laid| writing::source(&laid.page, number)) else { return };
        if source.kind == "memo" {
            // In this window, instead of one of its own.
            cx.emit(Leads::Memory(self.of, source.id));
        } else if let Some(go) = source::way(source, quote, self.of, cx) {
            window.defer(cx, move |window, cx| go(window, cx));
        } else if let Some(version) = source.version {
            let source = source.id;
            self.show_written(source, version, cx);
        } else {
            (self.lit, self.unfolded) = (Some(number), Some(Below::Sources));
            // Where it is, is known once the list is there.
            cx.on_next_frame(window, |this, window, cx| this.lit_at.scroll_to(window, cx));
            cx.notify();
        }
    }

    /// Shows the page as it was when somebody wrote on it, with what they wrote.
    fn show_written(&mut self, source: Uuid, version: u32, cx: &mut Context<Self>) {
        let newest = match self.then {
            None => self.page().map(|page| page.version),
            Some(_) => self.history.as_ref().and_then(Loaded::ready).and_then(|all| all.first()).map(|one| one.version),
        };
        if !self.has_history() {
            cx.emit(ShowHistory);
        }
        self.look_at(Some(version).filter(|version| newest != Some(*version)), cx);
        self.written = Some(Written { source, is_in_view: false });
        cx.notify();
    }

    /// Whether this is one of the lines that somebody wants to see where they came from.
    fn is_written(&self, page: &WikiPage, line: &WikiLine) -> bool {
        let is_it = |written: &Written| {
            let mut sources = line.sources.iter().filter_map(|cite| writing::source(page, cite.source));
            sources.any(|source| source.id == written.source)
        };
        self.written.as_ref().is_some_and(is_it)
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
        if let Some((words, path)) = picture(&block.markdown)
            && let Some(path) = linked_file(&laid.page, path)
        {
            // It is here in a moment.
            let Some(shown) = self.pictures.draw(path) else { return div().into_any_element() };
            let (words, path) = (SharedString::from(words.to_owned()), path.to_owned());
            return div()
                .id("picture")
                .flex()
                .py(px(6.))
                .child(shown)
                .cursor_pointer()
                .as_button(words, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.open_file(path.clone(), cx)))
                .into_any_element();
        }
        let Some(state) = laid.texts.get(&block.markdown) else { return div().into_any_element() };
        let this: WeakEntity<Self> = cx.weak_entity();
        let (targets, page) = (laid.targets.clone(), laid.page.clone());
        let on_link = move |url: &SharedString, click: &ClickEvent, window: &mut Window, cx: &mut App| match (
            target(url, &targets),
            linked_file(&page, url),
        ) {
            (Some(target), _) => drop(this.update(cx, |this, cx| this.follow(target, window, cx))),
            (None, Some(file)) => drop(this.update(cx, |this, cx| this.open_file(file.to_owned(), cx))),
            (None, None) => open_link(url, click, cx),
        };
        let (targets, page) = (laid.targets.clone(), laid.page.clone());
        let is_link =
            move |url: &str| target(url, &targets).is_some() || linked_file(&page, url).is_some() || is_safe(url);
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
        let pictures = self.pictures.clone();
        with_figures(TextView::new(state))
            .image_source(move |url| pictures.get(url).unwrap_or_else(|| ImageSource::from(url.clone())))
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_reading(&style)
            .text_color(ink)
            .list_style(StyleRefinement::default().text_color(style.colors.text_tertiary))
            .link(move |link, _| is_link(&link.url).then(|| link.clone()))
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
        let mut there = block.lines.iter().filter_map(|number| line(&laid.page, *number));
        let is_written = there.any(|line| self.is_written(&laid.page, line));
        let whole = div()
            .id(("block", block.lines.first().copied().unwrap_or_default() as usize))
            .pt(px(above))
            .when(is_written, |this| this.anchor_scroll(Some(self.lit_at.clone())));
        if let [line] = block.lines[..]
            && let Some(edit) = self.line.as_ref().filter(|edit| edit.writing.place == Place::Line(line))
        {
            return whole.child(self.writing(edit, cx)).into_any_element();
        }
        let style = cx.style();
        let last = block.lines.last().copied();
        let lines = || block.lines.iter().filter_map(|number| line(&laid.page, *number));
        let name = SharedString::from(format!("line-{}", last.unwrap_or_default()));
        let is_private = self.of == Audience::Private && laid.is_mixed && lines().any(|line| line.private);
        let notes = lines().flat_map(|line| &line.sources).any(|cite| cite.changed).then(|| changed_since(cx));
        let tools = (self.is_current() && !self.is_busy && self.line.is_none()).then(|| self.tools(&name, block, cx));
        let text = div()
            .group(name.clone())
            .relative()
            .flex()
            .gap(px(8.))
            .when(is_written, |this| this.mx(px(-8.)).px(px(8.)).rounded(px(6.)).bg(style.colors.selected))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.text(laid, block, cx))
                    .children(notes.map(|notes| div().pt(px(2.)).child(notes))),
            )
            .when(is_private, |this| {
                this.child(
                    div()
                        .id("private")
                        .flex_none()
                        .pt(px(5.))
                        .child(Icon::Lock.size(px(13.)).text_color(style.colors.text_tertiary))
                        .tooltip(|window, cx| Tooltip::new(NOT_IN_SHARED_CHATS).build(window, cx)),
                )
            })
            .children(tools);
        let added = self.line.as_ref().filter(|edit| last.is_some() && edit.writing.place == Place::After(last));
        whole.child(text).children(added.map(|edit| div().pt(px(5.)).child(self.writing(edit, cx)))).into_any_element()
    }

    fn tools(&self, name: &SharedString, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let only = if let [line] = block.lines[..] { Some(line) } else { None };
        let last = block.lines.last().copied();
        let edit = Button::icon_only("edit-line", Icon::Edit, "Edit").small().on_click(cx.listener(
            move |this, _, window, cx| match (only, this.laid.ready()) {
                (Some(line), _) => this.write(Place::Line(line), window, cx),
                // A table or a list with more under its items is easier to change as a whole.
                (None, Some(laid)) => cx.emit(Leads::Edit(laid.page.clone())),
                _ => {}
            },
        ));
        let add = Button::icon_only("add-below", Icon::Add, "Add below")
            .small()
            .on_click(cx.listener(move |this, _, window, cx| this.write(Place::After(last), window, cx)));
        // Only what stands there, without the words before it.
        let copy = only.zip(self.laid.ready()).and_then(|(number, laid)| detail(&laid.page, line(&laid.page, number)?));
        let copy = copy.map(|(_, value)| CopyButton::new("copy-detail", "Copy", value).small());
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
                .on_click(cx.listener(move |this, _, _, cx| this.remove(line, cx)))
        });
        // What is written in the corner of a table can be read all the same.
        let above = if block.data.is_some() { -20. } else { -4. };
        // Buttons with the same name take the clicks from each other, unless each is part of something else.
        div()
            .id(name.clone())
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
            .children(copy)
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
            .writing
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
                    .child(div().min_w_0().truncate().child(title(source)))
                    .child(Button::icon_only(("without", at), Icon::Close, "Remove source").small().on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(edit) = &mut this.line {
                                edit.writing.sources.retain(|other| other.id != id);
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
        let words = edit.text.read(cx).value();
        let is_code = edit.writing.is_code_now(&words);
        let this = cx.weak_entity();
        let field = Textarea::new(&edit.text).appearance(false).px(px(0.)).py(px(0.)).aria_label("Text").on_paste(
            move |item, window, cx| this.update(cx, |this, cx| paste(this, item, window, cx)).unwrap_or(false),
        );
        let field = if is_code { field.text_code(&style) } else { field.text_reading(&style) };
        let this = cx.weak_entity();
        let shows = edit.writing.shows_rows_as(&words).map(|shows| {
            let selected = Shows::ALL.iter().position(|other| *other == shows);
            Choice::new("shown-as", live::choices(), selected).width(px(170.)).on_pick(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(edit) = &mut this.line {
                        edit.writing.shows = Shows::ALL.get(index).copied();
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
        let done = if matches!(edit.writing.place, Place::Line(_)) { "Save" } else { "Add" };
        // A line that has no words any more goes away, but there is nothing to add without any.
        let is_nothing = matches!(edit.writing.place, Place::After(_)) && edit.text.read(cx).value().trim().is_empty();
        let done = Button::new("save-line", done).primary().small().busy(self.is_busy).disabled(is_nothing);
        let done = done.on_click(cx.listener(|this, _, _, cx| this.write_done(cx)));
        div()
            .id("writing")
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| drop_files(this, paths, window, cx)))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| drop_from_hub(this, files, window, cx)))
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
                let line = line(&laid.page, *side.lines.first()?)?;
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
                    .child(div().flex_1().min_w(px(220.)).child(self.text(laid, side, cx)).child(
                        div().text_caption(&style).child(known_from(&laid.page, line, &ZonedDateTime::now(), region())),
                    ))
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

    /// How many sources there are to look at. Who wrote what the assistant is told is in the version history.
    fn count_sources(laid: &Laid) -> usize {
        let is_told = laid.page.card.tells_the_assistant();
        match laid.page.sources.iter().all(|source| is_told && source.kind == "hand") {
            true => 0,
            false => laid.numbers.iter().collect::<HashSet<_>>().len(),
        }
    }

    fn sources(&self, laid: &Laid, cx: &mut Context<Self>) -> AnyElement {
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
                let leads = source::way(source, "", self.of, cx).is_some();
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
                            .child(div().text_body(&style).truncate().child(title(source)))
                            .child(div().text_caption(&style).truncate().child(details(source, &TimeZone::system()))),
                    );
                row.when(leads, |this| {
                    this.cursor_pointer()
                        .hover(|this| this.bg(c.subtle_hover))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_source(number, "", window, cx)))
                        .child(Icon::ChevronRight.size(px(13.)).flex_none().text_color(c.text_tertiary))
                })
                .into_any_element()
            })
            .collect();
        div().mx(px(-10.)).children(rows).into_any_element()
    }

    /// What belongs to the page besides its text, such as the scripts of a skill.
    fn files(&self, laid: &Laid, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The pictures in the text are there already.
        let shown: HashSet<&str> = laid.page.lines.iter().flat_map(|line| pictures_in(&line.text)).collect();
        let files: Vec<_> = laid.page.files.iter().filter(|file| !shown.contains(&*file.path)).collect();
        if files.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows: Vec<AnyElement> = files
            .into_iter()
            .enumerate()
            .map(|(at, file)| {
                let path = file.path.clone();
                div()
                    .id(("file", at))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|this| this.bg(c.subtle_hover))
                    .child(FileIcon::of(&file.path).size(px(18.)))
                    .child(div().flex_1().min_w_0().text_body(&style).truncate().child(file.path.clone()))
                    .child(div().flex_none().text_caption(&style).child(size(file.size.cast_signed())))
                    .as_button(file.path.clone(), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(path.clone(), cx)))
                    .into_any_element()
            })
            .collect();
        Some(section("Files", div().mx(px(-10.)).children(rows), cx))
    }

    /// Shows the text of a file. One that this computer would run can only be downloaded.
    fn open_file(&self, path: String, cx: &mut Context<Self>) {
        let Some(version) = self.laid.ready().map(|laid| laid.page.version) else { return };
        let then = self.then;
        // Every version of a file is another one.
        let mut known = DefaultHasher::new();
        (self.id, version, &path).hash(&mut known);
        let id = Uuid::from_u64_pair(self.id.as_u64_pair().0, known.finish());
        let name = path.rsplit('/').next().unwrap_or_default().to_owned();
        let (session, of, page) = (Account::session(cx), self.of, self.id);
        let bring = move |to: PathBuf| async move {
            Ok(hub_disk::write(to, session.wiki_file(of, page, &path, then).await?).await?)
        };
        let opened = if open::can_open(&name) {
            open::open(id, &name, bring, cx)
        } else {
            let asked = ask_where_to(&name, cx);
            cx.spawn(async move |_, cx| match asked.await {
                Some(to) => cx.update(|cx| online(cx, bring(to))).await,
                None => Ok(()),
            })
        };
        cx.spawn(async move |_, cx| {
            if let Err(error) = opened.await {
                cx.update(|cx| did_not_work("The file didn't open.", &error, cx));
            }
        })
        .detach();
    }

    fn linked_from(&self, laid: &Laid, cx: &mut Context<Self>) -> AnyElement {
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
                    .h(high(30.))
                    .px(px(11.))
                    .rounded(px(9.))
                    .bg(c.subtle_hover)
                    .hover(|this| this.bg(c.subtle_pressed))
                    .cursor_pointer()
                    .text_body(&style)
                    .child(card.name.clone())
                    .as_button(card.name.clone(), cx)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id))))
                    .into_any_element()
            })
            .collect();
        div().flex().flex_wrap().gap(px(8.)).children(pages).into_any_element()
    }

    /// What is below the text: who changed it last, what it rests on, and where else it is mentioned.
    fn below(&self, laid: &Laid, cx: &mut Context<Self>) -> AnyElement {
        let links = laid.page.linked_from.len();
        let sources = many(Self::count_sources(laid), "source", "sources");
        let all = [
            (Below::Sources, Self::count_sources(laid), sources),
            (Below::Links, links, format!("Linked from {}", many(links, "page", "pages"))),
        ];
        let buttons: Vec<Button> = all
            .into_iter()
            .filter(|(_, count, _)| *count > 0)
            .map(|(which, _, words)| {
                let is_open = self.unfolded == Some(which);
                Button::new(("below", which as usize), words).kind(Kind::Subtle).small().unfolds(is_open).on_click(
                    cx.listener(move |this, _, _, cx| {
                        (this.unfolded, this.lit) = (Some(which).filter(|_| !is_open), None);
                        cx.notify();
                    }),
                )
            })
            .collect();
        let unfolded = self.unfolded.map(|which| match which {
            Below::Sources => self.sources(laid, cx),
            Below::Links => self.linked_from(laid, cx),
        });
        div()
            .pt(px(36.))
            .flex()
            .flex_col()
            .child(self.facts(&laid.page, cx))
            .when(!buttons.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(4.)).ml(-Button::SMALL_EDGE).pt(px(6.)).children(buttons))
            })
            .child(smooth("below").children(unfolded.map(|unfolded| div().pt(px(6.)).child(unfolded))))
            .into_any_element()
    }

    /// Who changed it last, and when the assistant uses it.
    fn facts(&self, page: &WikiPage, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let card = &page.card;
        let style = cx.style();
        let c = &style.colors;
        let quiet = |icon: Icon, words: SharedString| {
            div()
                .flex()
                .items_center()
                .max_w_full()
                .gap(px(6.))
                .text_caption(&style)
                .child(icon.size(px(13.)).flex_none().text_color(c.text_tertiary))
                .child(div().min_w_0().child(words))
        };
        let changed = edited(card.changed_by.as_deref(), card.changed_at, &ZonedDateTime::now(), region());
        let by = if card.changed_by.is_some() { Icon::Edit } else { Icon::Assistant };
        let origin = page.origin.as_ref().and_then(|origin| {
            // One that somebody pasted or opened from a file is from nowhere that others could look.
            let from = match origin.from.as_str() {
                "" => None,
                from if from.starts_with(INCLUDED) => Some("Included with your hub".to_owned()),
                from => Some(format!("From {}", from.trim_start_matches("https://"))),
            };
            let version = Some(&origin.version).filter(|version| !version.is_empty());
            let version = version.map(|version| format!("version {version}"));
            let license = origin.license.as_ref().map(|license| format!("license {license}"));
            let words = [from, version, license].into_iter().flatten().collect::<Vec<_>>().join(", ");
            let address = Some(origin.from.clone()).filter(|from| is_safe(from));
            let icon = if address.is_some() { Icon::Globe } else { Icon::File };
            (!words.is_empty()).then(|| {
                quiet(icon, capital(&words).into()).id("origin").when_some(address, |this, address| {
                    this.cursor_pointer()
                        .hover(|this| this.text_color(c.accent_text))
                        .on_click(move |_, _, cx| cx.open_url(&address))
                })
            })
        });
        let needs = page.origin.as_ref().and_then(|origin| origin.needs());
        // Otherwise, the lines say it themselves.
        let is_private = self.of == Audience::Private && page.lines.iter().all(|line| line.private);
        let is_private = is_private && !page.lines.is_empty();
        let needs = needs.map(|needs| quiet(Icon::Info, format!("Compatibility: {needs}").into()));
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .when(self.is_current(), |this| this.child(quiet(by, changed.into())))
            .when(card.always || card.applies_to == Some(AppliesTo::Everything), |this| {
                this.child(quiet(Icon::Named("pin"), "Used in every conversation".into()))
            })
            .when(is_private, |this| this.child(quiet(Icon::Lock, NOT_IN_SHARED_CHATS.into())))
            .children(origin)
            .children(needs)
    }

    /// When the assistant uses a skill, for whoever wants something else.
    fn use_of(&self, card: &WikiCard, cx: &mut Context<Self>) -> Option<AnyElement> {
        const EACH: [(AppliesTo, &str, &str); 3] = [
            (AppliesTo::WhenItFits, "Automatically", "Your assistant uses it when it fits the task."),
            (AppliesTo::WhenAsked, "Only when asked", "Your assistant uses it when you ask for it by name."),
            (AppliesTo::Never, "Off", "Your assistant doesn't use it."),
        ];
        let now = EACH.iter().position(|(applies_to, ..)| card.applies_to.as_ref() == Some(applies_to))?;
        let options = EACH.iter().map(|(_, name, means)| Picked::from(*name).note(*means)).collect();
        let of = card.clone();
        let choice =
            Choice::new("use-skill", options, Some(now)).label("Use this skill").on_pick(move |index, _, cx| {
                if index != now
                    && let Some((applies_to, ..)) = EACH.get(index)
                {
                    use_skill(&of, applies_to.clone(), cx);
                }
            });
        let mut means = EACH[now].2.to_owned();
        if card.of != Audience::Private {
            means += " This applies to everyone who can see the skill.";
        }
        let choice = div().w_full().child(choice).child(form_words(means, cx));
        Some(FormGroup::new().child(choice).into_any_element())
    }

    /// What the page is called, and nothing else before the text. What the assistant goes by has its name in the toolbar.
    fn head(&self, laid: &Laid, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let card = &laid.page.card;
        if !self.is_main {
            let whose = AccessChip::new("part-access", Named::wiki_page(card.id), card.of).plain();
            return div()
                .flex()
                .items_center()
                .pb(px(8.))
                .child(div().flex_1().min_w_0().flex().child(whose))
                .child(self.actions(&laid.page, cx))
                .into_any_element();
        }
        let told = Told::of(card);
        let name = told.is_none().then(|| div().text_title(&style).child(card.name.clone()));
        // The assistant goes by the description of a skill. What a page is about is on the page, if it has anything on it.
        let is_shown = !card.about.is_empty() && (told == Some(Told::Skill) || laid.page.lines.is_empty());
        let about = is_shown
            .then(|| div().text_reading(&style).text_color(style.colors.text_secondary).child(card.about.clone()));
        let is_empty = name.is_none() && about.is_none();
        let head = div().flex().flex_col().gap(px(6.)).when(!is_empty, |this| this.pb(px(16.)));
        head.children(name).children(about).into_any_element()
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
        let told = Told::of(&laid.page.card);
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
            let what = match told {
                Some(Told::Skill) => "Add text",
                Some(Told::Instructions) => "Add an instruction",
                None => "Add a fact",
            };
            let add = Button::new("add-line", what)
                .icon(Icon::Add)
                .kind(Kind::Subtle)
                .small()
                .on_click(cx.listener(move |this, _, window, cx| this.write(Place::After(last), window, cx)));
            div().flex().ml(-Button::SMALL_EDGE).pt(px(10.)).child(add)
        });
        let text = div().children(pieces).children(add);
        let is_skill = told == Some(Told::Skill);
        let text = if is_skill { as_file(SKILL_FILE, text, cx) } else { text };
        let use_of = (is_skill && self.is_current()).then(|| self.use_of(&laid.page.card, cx)).flatten();
        div()
            .w_full()
            .child(smooth("notices").children(
                (!notices.is_empty()).then(|| div().flex().flex_col().gap(px(10.)).pb(px(18.)).children(notices)),
            ))
            .child(self.head(laid, cx))
            .children(use_of.map(|use_of| div().pb(px(20.)).child(use_of)))
            .child(text)
            .children(self.fields(laid))
            .children(self.files(laid, cx))
            .child(self.below(laid, cx))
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
                        let why = (!edit.why.is_empty()).then(|| edit.why.clone());
                        let words = besides(edit).into_iter().chain(why);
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
                            .child(div().text_body(&style).child(capital(&ago(edit.at))))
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
                            .children(words.map(|words| div().text_caption(&style).child(words)))
                            .as_button(capital(&ago(edit.at)), cx)
                            .aria_selected(is_shown)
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

/// What is written in a file, under its name.
fn as_file(name: &'static str, text: Div, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let head = div()
        .flex()
        .items_center()
        .gap(px(9.))
        .px(px(16.))
        .h(high(40.))
        .border_b_1()
        .border_color(c.divider)
        .child(FileIcon::of(name).size(px(18.)))
        .child(div().text_strong(&style).child(name));
    div().child(Card::new().flush().child(head).child(text.px(px(20.)).pt(px(18.)).pb(px(14.))))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_there = self.page().is_some_and(|page| self.then.is_none_or(|version| page.version == version));
        if let Some(written) = self.written.as_mut().filter(|written| is_there && !written.is_in_view) {
            written.is_in_view = true;
            self.lit_at.scroll_to(window, cx);
        }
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
                .child(body),
        )
    }
}
