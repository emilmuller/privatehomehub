//! The whole section: all pages in a list on the left, and beside it what somebody looks at.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, FocusHandle, KeyBinding, Pixels, Point, SharedString,
    Stateful, Subscription, Task, Window, actions, div, px,
};
use hub_app::{Account, InTab, Loaded, audiences, can_undo, faces, failure, keep_in, online, seen_by, seen_by_icon};
use hub_client::protocol::{
    Audience,
    search::{Find, Found},
    wiki::{SaveWikiPage, WikiCard, WikiPage},
};
use hub_ui::{
    ActiveStyle, AfterClick, Branch, Button, Edge, Field, Icon, JustClosed, ListKey, ListKeys, Notice, RightClickMenu,
    Scrolls, Side, StyledText, Sure, Tone, badge, branches, fold_arrow, high, search_key, side, side_heading,
    side_title, smooth, turns, wide, with_list,
};
use uuid::Uuid;

use crate::{
    LIST, WIKI,
    change::{unchanged, undo},
    deeds::{deeds, folder_deeds, remove, rename, rename_folder, thing},
    editor::{Editor, EditorEvent, NEW_PAGE},
    memories::Memories,
    overview::Overview,
    reading::{Leads, Reading},
    tree::{Row, fits, folders, rows},
};

actions!(wiki, [FindInWiki]);

const DEEPER: f32 = 14.;
/// Between the last letter and the question to the hub.
const PAUSE: Duration = Duration::from_millis(150);

/// What somebody looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Here {
    Overview,
    /// All of them, or one among them.
    Memories(Option<(Audience, Uuid)>),
    Page(Audience, Uuid),
}

impl Here {
    /// To come back to it, also after the app was closed.
    pub fn key(self) -> SharedString {
        match self {
            Self::Overview => WIKI.id.into(),
            Self::Memories(None) => format!("{}:memories", WIKI.id).into(),
            Self::Memories(Some((of, id))) => format!("{}:memory/{of}/{id}", WIKI.id).into(),
            Self::Page(of, id) => format!("{}:page/{of}/{id}", WIKI.id).into(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let mut parts = key.split('/');
        let (kind, of, id) = (parts.next()?, parts.next(), parts.next());
        let here = || Some((of?.parse().ok()?, id?.parse().ok()?));
        match kind {
            "memories" => Some(Self::Memories(None)),
            "memory" => here().map(|here| Self::Memories(Some(here))),
            "page" => here().map(|(of, id)| Self::Page(of, id)),
            _ => None,
        }
    }
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// One memory is among the others here.
    To(Here),
    Folder(Audience, String),
}

/// The rows of the list and what they are called, as they are drawn.
type Lines = Vec<(Line, SharedString)>;

enum Shown {
    Overview(Entity<Overview>),
    Memories(Entity<Memories>),
    Reading(Entity<Reading>),
    Editor(Entity<Editor>),
}

pub struct WikiPages {
    cards: Loaded<Vec<WikiCard>>,
    here: Here,
    shown: Shown,
    _hears: Option<Subscription>,
    search: Entity<InputState>,
    /// What the hub found in the text of the pages, and for which words.
    found: Option<(String, Vec<Found>)>,
    searching: Option<Task<()>>,
    /// Folders whose pages are not shown.
    folded: HashMap<Audience, HashSet<String>>,
    just_folded: JustClosed<(Audience, String)>,
    keys: ListKeys,
    /// A folder that somebody went to with the arrow keys. Otherwise the selected row is what is shown.
    folder: Option<(Audience, String)>,
    trouble: Option<SharedString>,
    /// What the tab says, so that it hears only of changes.
    told: Option<(SharedString, SharedString)>,
    focus: FocusHandle,
}

/// A page that somebody drags to another folder.
#[derive(Clone)]
struct DraggedPage(WikiCard);

struct Held {
    name: SharedString,
    at: Point<Pixels>,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        div().pl(self.at.x + px(12.)).pt(self.at.y + px(8.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(high(32.))
                .px(px(12.))
                .rounded(px(9.))
                .bg(c.flyout)
                .border_1()
                .border_color(c.flyout_border)
                .shadow_lg()
                .font_family(style.text_font.clone())
                .text_body(&style)
                .child(Icon::Book.size(px(15.)).text_color(c.accent_text))
                .child(self.name.clone()),
        )
    }
}

impl WikiPages {
    /// The section in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        Self::at(Here::Overview, window, cx)
    }

    /// The same, showing this if the window has just been opened.
    pub fn at(here: Here, window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| Self::new(here, window, cx))
    }

    fn new(here: Here, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };
        cx.bind_keys([KeyBinding::new(find, FindInWiki, Some("Wiki"))]);
        Loaded::follow(cx, &["wiki"], |this: &mut Self| &mut this.cards, |session| async move { session.wiki().await });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the wiki"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        })
        .detach();
        let mut this = Self {
            cards: Loaded::Loading,
            here,
            shown: Shown::Overview(cx.new(Overview::new)),
            _hears: None,
            search,
            found: None,
            searching: None,
            folded: HashMap::new(),
            just_folded: JustClosed::default(),
            keys: ListKeys::new(cx),
            folder: None,
            trouble: None,
            told: None,
            focus: cx.focus_handle(),
        };
        this.show(here, window, cx);
        this.keys.focus(window, cx);
        this
    }

    fn card(&self, of: Audience, id: Uuid) -> Option<&WikiCard> {
        self.cards.ready()?.iter().find(|card| card.of == of && card.id == id)
    }

    pub fn go(&mut self, here: Here, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(move |this, window, cx| this.show(here, window, cx), window, cx);
    }

    /// Goes on with something else, unless somebody still has to decide what happens to what they wrote.
    fn leave(
        &mut self,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(&self.shown, Shown::Editor(editor) if editor.read(cx).is_changed(cx)) {
            return then(self, window, cx);
        }
        let (this, there) = (cx.weak_entity(), window.window_handle());
        let leave = move |cx: &mut App| {
            let _ = there.update(cx, |_, window, cx| this.update(cx, |this, cx| then(this, window, cx)));
        };
        Sure::ask(
            "Discard changes?",
            "Your changes to this page haven't been saved.",
            "Discard",
            "Keep editing",
            leave,
            window,
            cx,
        );
    }

    fn show(&mut self, here: Here, window: &mut Window, cx: &mut Context<Self>) {
        self.here = here;
        self.folder = None;
        self.trouble = None;
        self.keys.reveal();
        match here {
            Here::Overview => {
                let overview = cx.new(Overview::new);
                self._hears = Some(cx.subscribe_in(&overview, window, Self::led));
                self.shown = Shown::Overview(overview);
            }
            Here::Memories(one) => {
                self._hears = None;
                self.shown = Shown::Memories(cx.new(|cx| Memories::new(one, window, cx)));
            }
            Here::Page(of, id) => {
                let reading = cx.new(|cx| Reading::new(of, id, cx));
                self._hears = Some(cx.subscribe_in(&reading, window, Self::led));
                self.shown = Shown::Reading(reading);
            }
        }
        // Whoever goes through the list with the arrow keys is not done with it.
        if !self.keys.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Whether somebody writes a page that is not there yet.
    fn is_making(&self, cx: &App) -> bool {
        matches!(&self.shown, Shown::Editor(editor) if editor.read(cx).is_new())
    }

    /// The tab and the taskbar say what is shown.
    fn tell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title: SharedString = match self.here {
            _ if self.is_making(cx) => NEW_PAGE.into(),
            Here::Overview => WIKI.name.into(),
            Here::Memories(_) => "Memories".into(),
            Here::Page(of, id) => self.card(of, id).map_or(WIKI.name.into(), |card| card.name.clone().into()),
        };
        let now = (self.here.key(), title);
        if self.told.as_ref() != Some(&now) {
            InTab::here(window, cx).shows(now.0.clone(), now.1.clone(), WIKI.icon, window, cx);
            self.told = Some(now);
        }
    }

    fn led<T: 'static>(&mut self, _: &Entity<T>, leads: &Leads, window: &mut Window, cx: &mut Context<Self>) {
        match leads {
            Leads::To(of, id) => self.go(Here::Page(*of, *id), window, cx),
            Leads::Memory(of, id) => self.go(Here::Memories(Some((*of, *id))), window, cx),
            Leads::New(name) => self.write(None, name, window, cx),
            Leads::Edit(page) => self.write(Some(page.clone()), "", window, cx),
            Leads::Away => self.go(Here::Overview, window, cx),
        }
    }

    pub fn new_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(|this, window, cx| this.write(None, "", window, cx), window, cx);
    }

    fn new_page_in(&mut self, folder: (Audience, String), window: &mut Window, cx: &mut Context<Self>) {
        let write = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.folder = Some(folder.clone());
            this.write(None, "", window, cx);
        };
        self.leave(write, window, cx);
    }

    /// Changes a page, or makes a new one with this name.
    fn write(&mut self, page: Option<Arc<WikiPage>>, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A new page is most likely about something close to what somebody looks at.
        let beside = self.folder.clone().or_else(|| match self.here {
            Here::Page(of, id) => self.card(of, id).map(|card| (of, card.folder.clone())),
            _ => None,
        });
        let cards = self.cards.ready().map_or(&[][..], |cards| cards);
        let of_each = audiences(cx).into_iter().map(|of| (of, folders(cards.iter().filter(|card| card.of == of))));
        let folders: HashMap<Audience, Vec<String>> = of_each.collect();
        let (of, folder) = beside.unwrap_or((Audience::Private, String::new()));
        let editor = cx.new(|cx| match page {
            Some(page) => Editor::of(&page, folders, window, cx),
            None => Editor::blank(of, folder, name, folders, window, cx),
        });
        self._hears = Some(cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
            EditorEvent::Done(of, id) => this.show(Here::Page(*of, *id), window, cx),
            EditorEvent::Cancel => this.go(this.here, window, cx),
        }));
        self.shown = Shown::Editor(editor);
        cx.notify();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_owned();
        self.searching = None;
        cx.notify();
        if words.is_empty() {
            self.found = None;
            return;
        }
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let find =
                Find { text: words.clone(), kinds: vec!["wiki".into()], most: 20, is_typing: true, ..Find::default() };
            let answer = cx.update(|cx| {
                let session = Account::session(cx);
                online(cx, async move { session.find(&find).await })
            });
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                // Without an answer, the names of the pages are still looked through.
                this.found = answer.ok().map(|found| (words, found.finds));
                cx.notify();
            });
        }));
    }

    /// Puts a page into another folder.
    fn move_page(&mut self, card: &WikiCard, folder: String, cx: &mut Context<Self>) {
        if card.folder == folder {
            return;
        }
        if let Loaded::Ready(cards) = &mut self.cards
            && let Some(card) = cards.iter_mut().find(|other| other.id == card.id)
        {
            card.folder.clone_from(&folder);
        }
        let (session, of, id) = (Account::session(cx), card.of, card.id);
        let answer = online(cx, async move {
            let before = unchanged(&session.wiki_page(of, id).await?);
            let after = session.save_wiki_page(&SaveWikiPage { folder, ..before.clone() }).await?;
            Ok::<_, hub_client::Error>((before, unchanged(&after.page)))
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok((before, after)) => can_undo(move |session| undo(session, before, after), cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> Side {
        let new = Button::icon_only("new-page", Icon::Add, "New page")
            .on_click(cx.listener(|this, _, window, cx| this.new_page(window, cx)));
        let words = self.search.read(cx).value().trim().to_owned();
        let mut lines = Lines::new();
        let content =
            if words.is_empty() { self.everything(&mut lines, cx) } else { self.results(&words, &mut lines, cx) };
        let at = self.selected();
        let on_key = || {
            let on_key = cx.listener(Self::on_key);
            move |key: ListKey<Line>, window: &mut Window, cx: &mut App| on_key(&key, window, cx)
        };
        let search = self.search.downgrade();
        let clear = move |window: &mut Window, cx: &mut App| {
            let _ = search.update(cx, |search, cx| search.set_value("", window, cx));
        };
        let search = Field::new(&self.search, "Search the wiki").bare().icon(Icon::Search);
        let search = div()
            .flex_none()
            .px(px(8.))
            .pb(px(8.))
            .child(self.keys.field_over(div(), lines.clone(), on_key(), clear).child(search));
        let content =
            div().size_full().flex().flex_col().child(side_title(WIKI.name, new, window, cx)).child(search).child(
                self.keys
                    .over(div(), lines, at.as_ref(), on_key(), cx)
                    .id("wiki-pages")
                    .track_scroll(self.keys.scroll())
                    .flex_1()
                    .min_h_0()
                    .scrolls()
                    .px(px(8.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(content),
            );
        side(LIST.0, Edge::Left, LIST.1, content, cx)
    }

    /// The selected row. A page that somebody writes has none yet.
    fn selected(&self) -> Option<Line> {
        if let Some((of, path)) = &self.folder {
            return Some(Line::Folder(*of, path.clone()));
        }
        let here = if matches!(self.here, Here::Memories(_)) { Here::Memories(None) } else { self.here };
        (!matches!(self.shown, Shown::Editor(_))).then_some(Line::To(here))
    }

    fn on_key(&mut self, key: &ListKey<Line>, window: &mut Window, cx: &mut Context<Self>) {
        let card = |here: &Here| match here {
            Here::Page(of, id) => self.card(*of, *id).cloned(),
            _ => None,
        };
        match key {
            ListKey::Select(Line::To(here)) => self.go(*here, window, cx),
            ListKey::Select(Line::Folder(of, path)) => {
                self.folder = Some((*of, path.clone()));
                cx.notify();
            }
            ListKey::Open(Line::To(here)) => match card(here) {
                Some(card) => hub_app::open_window(thing(&card), cx),
                None => window.focus_next(cx),
            },
            ListKey::Open(Line::Folder(of, path)) => self.fold(*of, path, None, cx),
            ListKey::Rename(Line::To(here)) => {
                if let Some(card) = card(here) {
                    rename(&card, window, cx);
                }
            }
            ListKey::Rename(Line::Folder(of, path)) => rename_folder(path, self.inside(*of, path), window, cx),
            ListKey::Delete(Line::To(here)) => {
                if let Some(card) = card(here) {
                    remove(&card, cx);
                }
            }
            ListKey::Unfold(Line::Folder(of, path)) => self.fold(*of, path, Some(false), cx),
            ListKey::Fold(Line::Folder(of, path)) if !self.is_folded(*of, path) => {
                self.fold(*of, path, Some(true), cx);
            }
            // To the folder that it is in.
            ListKey::Fold(line) => {
                let above = match line {
                    Line::Folder(of, path) => path.rsplit_once('/').map(|(above, _)| (*of, above.to_owned())),
                    Line::To(here) => {
                        card(here).filter(|card| !card.folder.is_empty()).map(|card| (card.of, card.folder))
                    }
                };
                if let Some(above) = above {
                    self.folder = Some(above);
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn is_folded(&self, of: Audience, path: &str) -> bool {
        self.folded.get(&of).is_some_and(|folded| folded.contains(path))
    }

    /// Hides what is in a folder, or shows it. `None` does whichever is not so.
    fn fold(&mut self, of: Audience, path: &str, hides: Option<bool>, cx: &mut Context<Self>) {
        let hides = hides.unwrap_or(!self.is_folded(of, path));
        let folded = self.folded.entry(of).or_default();
        if hides {
            folded.insert(path.to_owned());
            self.just_folded.add((of, path.to_owned()));
        } else {
            folded.remove(path);
        }
        cx.notify();
    }

    fn everything(&self, lines: &mut Lines, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let at = self.selected();
        let mut place = |id: &'static str, icon, name: &'static str, here: Here, cx: &mut Context<Self>| {
            let line = Line::To(here);
            let is_here = at.as_ref() == Some(&line);
            lines.push((line, name.into()));
            self.keys
                .item(id, icon, name, is_here, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.go(here, window, cx)))
                .into_any_element()
        };
        let mut all = vec![
            place("overview", Icon::Home, "Overview", Here::Overview, cx),
            place("memories", Icon::Notes, "Memories", Here::Memories(None), cx),
        ];
        let cards = self.cards.ready().map_or(&[][..], |cards| cards);
        for of in audiences(cx) {
            let mut own = cards.iter().filter(|card| card.of == of).peekable();
            if own.peek().is_none() {
                continue;
            }
            all.push(self.heading(of, cx));
            let none = HashSet::new();
            let just_folded = |path: &str| self.just_folded.has(&(of, path.to_owned()));
            let rows = rows(own, self.folded.get(&of).unwrap_or(&none), &just_folded);
            // The keys don't go to what is about to disappear.
            let mut closed = None;
            let mut named = |depth: usize, line: Line, name: &str| {
                if closed.is_none_or(|above| depth <= above) {
                    closed = matches!(&line, Line::Folder(of, path) if self.is_folded(*of, path)).then_some(depth);
                    lines.push((line, name.to_owned().into()));
                }
            };
            let rows = rows.into_iter().map(|row| match row {
                Row::Folder { path, name, depth, is_open, conflicts } => {
                    named(depth, Line::Folder(of, path.clone()), &name);
                    let id = SharedString::from(format!("in-{of}-{path}"));
                    let line = self.folder(of, path, name, depth, is_open, cx);
                    // While it is open, the pages say so themselves.
                    let hidden = if is_open { 0 } else { conflicts as usize };
                    let line = line.when(hidden > 0, |line| line.child(badge(hidden, &cx.style()))).into_any_element();
                    Branch { key: id.into(), line, depth, opens: Some(is_open) }
                }
                Row::Page { card, depth } => {
                    named(depth, Line::To(Here::Page(card.of, card.id)), &card.name);
                    let line = self.line(card, depth, None, cx);
                    Branch { key: card.id.into(), line, depth, opens: None }
                }
            });
            all.push(branches(SharedString::from(format!("pages-{of}")), px(1.), rows).into_any_element());
        }
        all
    }

    /// Pages can also be dropped here, to take them out of their folder.
    fn heading(&self, of: Audience, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.style().colors.clone();
        div()
            .id(SharedString::from(of.to_string()))
            .rounded(px(7.))
            .drag_over::<DraggedPage>(
                move |this, dragged, _, _| {
                    if dragged.0.of == of { this.bg(c.selected) } else { this }
                },
            )
            .on_drop(cx.listener(move |this, DraggedPage(card): &DraggedPage, _, cx| {
                if card.of == of {
                    this.move_page(card, String::new(), cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_end()
                    .pr(px(8.))
                    .child(side_heading(seen_by(of, cx), cx).flex_1().min_w_0().truncate())
                    .children(faces(of, 14., c.side, cx)),
            )
            .into_any_element()
    }

    fn folder(
        &self,
        of: Audience,
        path: String,
        name: String,
        depth: usize,
        is_open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = cx.style().colors.clone();
        let (folding, shared) = (path.clone(), path.clone());
        let is_here = self.folder.as_ref().is_some_and(|(whose, at)| *whose == of && *at == path);
        let page = cx.weak_entity();
        let arrow = fold_arrow(is_open, wide(16.), cx);
        self.keys
            .item_with(format!("{of}-{path}"), arrow, name, None, is_here, cx)
            .pl(px(DEEPER * depth as f32 + 10.))
            .drag_over::<DraggedPage>(move |this, dragged, _, _| match dragged.0.of == of {
                true => this.bg(c.selected).text_color(c.accent_text),
                false => this,
            })
            .on_drop(cx.listener(move |this, DraggedPage(card): &DraggedPage, _, cx| {
                if card.of == of {
                    this.move_page(card, path.clone(), cx);
                }
            }))
            .right_click_menu(move |_, cx| {
                let inside = page.upgrade().map_or_else(Vec::new, |page| page.read(cx).inside(of, &shared));
                let (page, folder) = (page.clone(), (of, shared.clone()));
                let new_page = move |window: &mut Window, cx: &mut App| {
                    let _ = page.update(cx, |page, cx| page.new_page_in(folder.clone(), window, cx));
                };
                folder_deeds(&shared, inside, new_page)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.folder = Some((of, folding.clone()));
                this.fold(of, &folding, None, cx);
            }))
    }

    /// `text` is what fits the words that somebody looks for.
    fn line(&self, card: &WikiCard, depth: usize, text: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let here = Here::Page(card.of, card.id);
        let is_here = self.selected() == Some(Line::To(here));
        let (held, menu_of, opens) = (card.clone(), card.clone(), card.clone());
        let is_result = text.is_some();
        div()
            .id(card.id)
            .aria_label(card.name.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.))
            .min_h(px(30.))
            .pl(px(DEEPER * depth as f32 + 10.))
            .pr(px(10.))
            .when(text.is_some(), |this| this.py(px(5.)))
            .map(|this| self.keys.row(this, is_here, cx))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| match event.click_count() {
                2 => hub_app::open_window(thing(&opens), cx),
                _ => this.go(here, window, cx),
            }))
            .right_click_menu(move |_, _| deeds(&menu_of))
            .on_drag(DraggedPage(held), |DraggedPage(card), at, _, cx| {
                cx.new(|_| Held { name: card.name.clone().into(), at })
            })
            .child(Icon::Book.size(px(15.)).flex_none().text_color(if is_here {
                c.accent_text
            } else {
                c.text_tertiary
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(card.name.clone()))
                    .children(text.map(|text| div().text_caption(&style).truncate().child(text))),
            )
            // In the list, the pages stand below a heading that says so.
            .when(is_result, |this| {
                this.child(seen_by_icon(card.of).size(px(12.)).flex_none().text_color(c.text_tertiary))
            })
            .when(card.open > 0, |this| this.child(badge(card.open as usize, &style)))
            .into_any_element()
    }

    /// The pages in a folder and in the folders below it.
    fn inside(&self, of: Audience, path: &str) -> Vec<WikiCard> {
        let folder = search_key(path);
        let is_in = |card: &&WikiCard| {
            let there = search_key(&card.folder);
            let below = there.strip_prefix(folder.as_str());
            card.of == of && below.is_some_and(|below| below.is_empty() || below.starts_with('/'))
        };
        self.cards.ready().map_or(&[][..], |cards| cards).iter().filter(is_in).cloned().collect()
    }

    fn results(&self, words: &str, lines: &mut Lines, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cards = self.cards.ready().map_or(&[][..], |cards| cards);
        let named: Vec<&WikiCard> = cards.iter().filter(|card| fits(card, words)).collect();
        let found = self.found.iter().flat_map(|(_, found)| found).filter_map(|found| {
            let id = found.part_id.unwrap_or(found.id);
            let card = cards.iter().find(|card| card.id == id)?;
            (!named.iter().any(|named| named.id == id)).then(|| (card, found.text.clone()))
        });
        let found: Vec<(&WikiCard, String)> = found.collect();
        if named.is_empty() && found.is_empty() {
            let is_done = self.found.as_ref().is_some_and(|(known, _)| known == words);
            let style = cx.style();
            let nothing = div().px(px(10.)).py(px(8.)).text_caption(&style).child("No results");
            return if is_done { vec![nothing.into_any_element()] } else { Vec::new() };
        }
        let named = named.into_iter().map(|card| (card, card.about.clone()));
        let all = named.chain(found).map(|(card, text)| {
            lines.push((Line::To(Here::Page(card.of, card.id)), card.name.clone().into()));
            self.line(card, 0, Some(text), cx)
        });
        all.collect()
    }
}

impl Render for WikiPages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tell(window, cx);
        let shown: AnyView = match &self.shown {
            Shown::Overview(shown) => shown.clone().into(),
            Shown::Memories(shown) => shown.clone().into(),
            Shown::Reading(shown) => shown.clone().into(),
            Shown::Editor(shown) => shown.clone().into(),
        };
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().p(px(12.)).child(Notice::new(Tone::Caution, "Something went wrong").text(words)));
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .child(smooth("trouble").children(trouble))
            .child(div().flex_1().min_h_0().child(turns("shown", shown, window, cx)));
        let list = self.list(window, cx);
        div()
            .key_context("Wiki")
            .track_focus(&self.focus)
            .size_full()
            .on_action(cx.listener(|this, _: &FindInWiki, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .child(with_list(list, page, AfterClick::Goes, window, cx))
    }
}
