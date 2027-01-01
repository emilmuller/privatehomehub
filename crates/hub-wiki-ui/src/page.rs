//! The whole section: all pages in a list on the left, and beside it what somebody looks at.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, FocusHandle, KeyBinding, Pixels, Point, SharedString,
    Stateful, Subscription, Task, Window, actions, div, px,
};
use hub_app::{
    Account, AskHub, InTab, Print, audiences, failure, keep_in, online, seen_by, seen_by_icon, seen_by_whom,
};
use hub_client::protocol::{
    Audience,
    search::{Find, Found},
    wiki::WikiPage,
};
use hub_ui::{
    ActiveStyle, AfterClick, Branch, Button, Edge, Field, Icon, JustClosed, ListKey, ListKeys, Notice, OnGlass,
    RightClickMenu, Scrolls, Side, StyledText, Tone, Tools, badge, branches, fold_arrow, glass, high, side,
    side_heading, side_title, smooth, turns, wide, with_list,
};
use hub_views::wiki::{
    subjects::Subject,
    tree::{Row, folders, inside, results, rows},
};
use uuid::Uuid;

use crate::{
    LIST, WIKI,
    deeds::{can_undo_all, deeds, folder_deeds, move_to, print_page, remove, rename, rename_folder, thing},
    editor::{Editor, EditorEvent, NEW_PAGE, leave},
    guide::{self, Told},
    memories::Memories,
    overview::Overview,
    pages::Pages,
    reading::Leads,
    tables::{AllTables, TablePage},
    whole::Whole,
};

actions!(wiki, [FindInWiki]);

const DEEPER: f32 = 14.;
/// Between the last letter and the question to the hub.
const PAUSE: Duration = Duration::from_millis(150);

/// What somebody looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Here {
    Overview,
    /// All of them, or one among them.
    Memories(Option<(Audience, Uuid)>),
    Tables,
    /// By its name in the database.
    Table(String),
    Page(Audience, Uuid),
}

impl Here {
    /// To come back to it, also after the app was closed.
    pub fn key(&self) -> SharedString {
        match self {
            Self::Overview => WIKI.id.into(),
            Self::Tables => format!("{}:tables", WIKI.id).into(),
            Self::Table(name) => format!("{}:table/{name}", WIKI.id).into(),
            Self::Memories(None) => format!("{}:memories", WIKI.id).into(),
            Self::Memories(Some((of, id))) => format!("{}:memory/{of}/{id}", WIKI.id).into(),
            Self::Page(of, id) => format!("{}:page/{of}/{id}", WIKI.id).into(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let mut parts = key.splitn(3, '/');
        let (kind, of, id) = (parts.next()?, parts.next(), parts.next());
        let here = || Some((of?.parse().ok()?, id?.parse().ok()?));
        match kind {
            "tables" => Some(Self::Tables),
            "table" => Some(Self::Table(key.split_once('/')?.1.into())),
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
    Tables(Entity<AllTables>),
    Table(Entity<TablePage>),
    Page(Entity<Whole>),
    Editor(Entity<Editor>),
}

pub struct WikiPages {
    pages: Entity<Pages>,
    here: Here,
    /// The pages were not known when somebody opened this one.
    is_unknown: bool,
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
struct DraggedPage(Subject);

impl DraggedPage {
    /// The folders of a page are those of whoever can see most of it.
    fn is_of(&self, of: Audience) -> bool {
        self.0.main().of == of
    }
}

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
                .on_glass(glass(px(9.)).high(1.6))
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
        let pages = Pages::all(cx);
        cx.observe_in(&pages, window, |this, _, window, cx| {
            // Before the pages were known, nobody could tell what this one is.
            if this.is_unknown {
                this.show(this.here.clone(), window, cx);
            }
            cx.notify();
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the wiki"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        })
        .detach();
        let mut this = Self {
            here: here.clone(),
            is_unknown: false,
            shown: Shown::Overview(cx.new(|cx| Overview::new(&pages, cx))),
            pages,
            _hears: None,
            search,
            found: None,
            searching: None,
            folded: HashMap::new(),
            just_folded: JustClosed::default(),
            keys: ListKeys::new("Pages", cx),
            folder: None,
            trouble: None,
            told: None,
            focus: cx.focus_handle(),
        };
        this.show(here.clone(), window, cx);
        this.keys.focus(window, cx);
        this
    }

    fn subject<'a>(&self, of: Audience, id: Uuid, cx: &'a App) -> Option<&'a Subject> {
        self.pages.read(cx).subject(of, id)
    }

    pub fn go(&mut self, here: Here, window: &mut Window, cx: &mut Context<Self>) {
        leave(self, self.editor(), move |this, window, cx| this.show(here.clone(), window, cx), window, cx);
    }

    fn editor(&self) -> Option<Entity<Editor>> {
        if let Shown::Editor(editor) = &self.shown { Some(editor.clone()) } else { None }
    }

    fn show(&mut self, here: Here, window: &mut Window, cx: &mut Context<Self>) {
        if let (Here::Page(of, id), Shown::Page(shown)) = (&here, &self.shown)
            && shown.read(cx).has(*of, *id, cx)
        {
            let id = *id;
            // It is another part of the page that is there.
            shown.update(cx, |shown, cx| shown.seek(id, cx));
            self.here = here;
            return cx.notify();
        }
        if let Here::Page(of, id) = here {
            let pages = self.pages.read(cx);
            self.is_unknown = pages.loaded().ready().is_none();
            // What the assistant goes by is in its window, wherever the link to it is.
            if let Some(kind) = pages.card(of, id).and_then(Told::of) {
                guide::show(kind, of, id, cx);
                if matches!(self.here, Here::Page(now, page) if (now, page) == (of, id)) {
                    self.show(Here::Overview, window, cx);
                }
                return;
            }
        }
        self.here = here.clone();
        self.folder = None;
        self.trouble = None;
        self.keys.reveal();
        match here {
            Here::Overview => {
                let overview = cx.new(|cx| Overview::new(&self.pages, cx));
                self._hears = Some(cx.subscribe_in(&overview, window, Self::led));
                self.shown = Shown::Overview(overview);
            }
            Here::Memories(one) => {
                self._hears = None;
                self.shown = Shown::Memories(cx.new(|cx| Memories::new(one, window, cx)));
            }
            Here::Tables => {
                let tables = cx.new(AllTables::new);
                self._hears = Some(cx.subscribe_in(&tables, window, Self::led));
                self.shown = Shown::Tables(tables);
            }
            Here::Table(name) => {
                let table = cx.new(|cx| TablePage::new(&name, window, cx));
                self._hears = Some(cx.subscribe_in(&table, window, Self::led));
                self.shown = Shown::Table(table);
            }
            Here::Page(of, id) => {
                let page = cx.new(|cx| Whole::new(of, id, &self.pages, LIST, cx));
                self._hears = Some(cx.subscribe_in(&page, window, Self::led));
                self.shown = Shown::Page(page);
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
        let title: SharedString = match &self.here {
            _ if self.is_making(cx) => NEW_PAGE.into(),
            Here::Overview => WIKI.name.into(),
            Here::Memories(_) => "Memories".into(),
            Here::Tables => "Tables".into(),
            Here::Table(..) => match &self.shown {
                Shown::Table(table) => table.read(cx).title().unwrap_or_else(|| "Tables".into()),
                _ => "Tables".into(),
            },
            Here::Page(of, id) => {
                self.subject(*of, *id, cx).map_or(WIKI.name.into(), |subject| subject.main().name.clone().into())
            }
        };
        let now = (self.here.key(), title);
        if self.told.as_ref() != Some(&now) {
            InTab::here(window, cx).shows(now.0.clone(), now.1.clone(), WIKI.icon, window, cx);
            self.told = Some(now);
        }
    }

    fn led<T: 'static>(&mut self, _: &Entity<T>, leads: &Leads, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(leads, window, cx);
    }

    pub fn follow(&mut self, leads: &Leads, window: &mut Window, cx: &mut Context<Self>) {
        match leads {
            Leads::To(of, id) => self.go(Here::Page(*of, *id), window, cx),
            Leads::Memory(of, id) => self.go(Here::Memories(Some((*of, *id))), window, cx),
            Leads::Tables => self.go(Here::Tables, window, cx),
            Leads::Table(name) => self.go(Here::Table(name.clone()), window, cx),
            Leads::New(name) => {
                let name = name.clone();
                leave(self, self.editor(), move |this, window, cx| this.write(None, &name, window, cx), window, cx);
            }
            Leads::Edit(page) => self.write(Some(page.clone()), "", window, cx),
            Leads::Away => {
                let list = if matches!(self.here, Here::Table(..)) { Here::Tables } else { Here::Overview };
                self.go(list, window, cx);
            }
        }
    }

    pub fn new_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        leave(self, self.editor(), |this, window, cx| this.write(None, "", window, cx), window, cx);
    }

    fn new_page_in(&mut self, folder: (Audience, String), window: &mut Window, cx: &mut Context<Self>) {
        let write = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.folder = Some(folder.clone());
            this.write(None, "", window, cx);
        };
        leave(self, self.editor(), write, window, cx);
    }

    /// Changes a page, or makes a new one with this name.
    fn write(&mut self, page: Option<Arc<WikiPage>>, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A new page is most likely for the same people as what somebody looks at. It can be about anything, so only a folder
        // that they went to is one that they chose.
        let beside = self.folder.clone().or_else(|| match &self.here {
            Here::Page(of, _) => Some((*of, String::new())),
            _ => None,
        });
        let subjects = self.pages.read(cx).subjects();
        let known = |subject: &&Subject| !subject.tells_the_assistant();
        let in_each =
            |of| folders(subjects.iter().filter(known).filter(|subject| subject.parts().any(|card| card.of == of)));
        let of_each = audiences(cx).into_iter().map(|of| (of, in_each(of)));
        let folders: HashMap<Audience, Vec<String>> = of_each.collect();
        let (of, folder) = beside.unwrap_or((Audience::OF_NEW, String::new()));
        let editor = cx.new(|cx| match page {
            Some(page) => Editor::of(&page, folders, window, cx),
            None => Editor::blank(of, folder, name, folders, window, cx),
        });
        self._hears = Some(cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
            EditorEvent::Done(of, id) => this.show(Here::Page(*of, *id), window, cx),
            EditorEvent::Cancel => this.go(this.here.clone(), window, cx),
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
            let find = Find {
                text: words.clone(),
                kinds: ["wiki", "instructions", "skill"].map(str::to_owned).to_vec(),
                most: 20,
                is_typing: true,
                ..Find::default()
            };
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
    fn move_page(&mut self, subject: &Subject, folder: String, cx: &mut Context<Self>) {
        if subject.parts().all(|card| card.folder == folder) {
            return;
        }
        let ids = subject.parts().map(|card| card.id).collect();
        self.pages.update(cx, |pages, cx| pages.move_to(&folder, &ids, cx));
        cx.ask(move_to(subject.clone(), folder, Account::session(cx)), |this, answer, cx| {
            match answer {
                Ok(changed) => can_undo_all(changed, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> Side {
        let new = Button::icon_only("new-page", Icon::Add, "New page")
            .on_click(cx.listener(|this, _, window, cx| this.new_page(window, cx)));
        let words = self.search.read(cx).value().trim().to_owned();
        let mut lines = Lines::new();
        let content =
            if words.is_empty() { self.everything(&mut lines, cx) } else { self.results(&words, &mut lines, cx) };
        let at = self.selected(cx);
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
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(side_title(WIKI.name, Tools::new().tool(new), window, cx))
            .child(search)
            .child(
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
    fn selected(&self, cx: &App) -> Option<Line> {
        if let Some((of, path)) = &self.folder {
            return Some(Line::Folder(*of, path.clone()));
        }
        let here = match &self.here {
            Here::Memories(_) => Here::Memories(None),
            Here::Table(..) => Here::Tables,
            // The list has every page once, whichever of its parts somebody came for.
            Here::Page(of, id) => self.subject(*of, *id, cx).map_or(self.here.clone(), first),
            here => here.clone(),
        };
        (!matches!(self.shown, Shown::Editor(_))).then_some(Line::To(here))
    }

    fn on_key(&mut self, key: &ListKey<Line>, window: &mut Window, cx: &mut Context<Self>) {
        let subject = |here: &Here| match here {
            Here::Page(of, id) => self.subject(*of, *id, cx).cloned(),
            _ => None,
        };
        match key {
            ListKey::Select(Line::To(here)) => self.go(here.clone(), window, cx),
            ListKey::Select(Line::Folder(of, path)) => {
                self.folder = Some((*of, path.clone()));
                cx.notify();
            }
            ListKey::Open(Line::To(here)) => match subject(here) {
                Some(subject) if subject.tells_the_assistant() => self.go(here.clone(), window, cx),
                Some(subject) => hub_app::open_window(thing(subject.main()), cx),
                None => window.focus_next(cx),
            },
            ListKey::Open(Line::Folder(of, path)) => self.fold(*of, path, None, cx),
            ListKey::Rename(Line::To(here)) => {
                if let Some(subject) = subject(here) {
                    rename(&subject, window, cx);
                }
            }
            ListKey::Rename(Line::Folder(of, path)) => {
                rename_folder(path, inside(&self.pages.read(cx).subjects(), *of, path, true), window, cx)
            }
            ListKey::Delete(Line::To(here)) => {
                if let Some(subject) = subject(here) {
                    remove(&subject, cx);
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
                    Line::To(here) => subject(here)
                        .map(|subject| (subject.main().of, subject.main().folder.clone()))
                        .filter(|(_, folder)| !folder.is_empty()),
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
        let at = self.selected(cx);
        let mut place = |id: &'static str, icon, name: &'static str, here: Here, cx: &mut Context<Self>| {
            let line = Line::To(here.clone());
            let is_here = at.as_ref() == Some(&line);
            lines.push((line, name.into()));
            self.keys
                .item(id, icon, name, is_here, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.go(here.clone(), window, cx)))
                .into_any_element()
        };
        let mut all = vec![
            place("overview", Icon::Home, "Overview", Here::Overview, cx),
            place("memories", Icon::Notes, "Memories", Here::Memories(None), cx),
            place("tables", Icon::Table, "Tables", Here::Tables, cx),
        ];
        let subjects = self.pages.read(cx).subjects();
        for of in audiences(cx) {
            let mut own =
                subjects.iter().filter(|subject| subject.main().of == of && !subject.tells_the_assistant()).peekable();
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
                Row::Page { subject, depth } => {
                    named(depth, Line::To(first(subject)), &subject.main().name);
                    let line = self.line(subject, depth, None, cx);
                    Branch { key: subject.main().id.into(), line, depth, opens: None }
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
                    if dragged.is_of(of) { this.bg(c.selected) } else { this }
                },
            )
            .on_drop(cx.listener(move |this, dragged: &DraggedPage, _, cx| {
                if dragged.is_of(of) {
                    this.move_page(&dragged.0, String::new(), cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_end()
                    .pr(px(8.))
                    .child(side_heading(seen_by_whom(of, cx), cx).flex_1().min_w_0().truncate()),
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
            .drag_over::<DraggedPage>(move |this, dragged, _, _| match dragged.is_of(of) {
                true => this.bg(c.selected).text_color(c.accent_text),
                false => this,
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedPage, _, cx| {
                if dragged.is_of(of) {
                    this.move_page(&dragged.0, path.clone(), cx);
                }
            }))
            .right_click_menu(move |_, cx| {
                let inside = page
                    .upgrade()
                    .map_or_else(Vec::new, |page| inside(&page.read(cx).pages.read(cx).subjects(), of, &shared, false));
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
    fn line(&self, subject: &Subject, depth: usize, text: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let card = subject.main();
        let here = first(subject);
        let is_here = self.selected(cx) == Some(Line::To(here.clone()));
        let (held, menu_of) = (subject.clone(), subject.clone());
        let opens = Some(card.clone()).filter(|_| !subject.tells_the_assistant());
        // In the list, the pages stand below a heading that says who can see them.
        let is_result = text.is_some();
        let seen_by_few = subject.others().first().map(|part| {
            let hint: SharedString = format!("Includes a part visible to: {}", seen_by(part.of, cx)).into();
            div()
                .id("other-part")
                .flex_none()
                .child(seen_by_icon(part.of).size(px(12.)).text_color(c.text_tertiary))
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        });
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
            .when(is_result, |this| this.py(px(5.)))
            .map(|this| self.keys.row(this, is_here, cx))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| match (event.click_count(), &opens) {
                (2, Some(card)) => hub_app::open_window(thing(card), cx),
                _ => this.go(here.clone(), window, cx),
            }))
            .right_click_menu(move |_, _| deeds(&menu_of))
            .on_drag(DraggedPage(held), |DraggedPage(subject), at, _, cx| {
                cx.new(|_| Held { name: subject.main().name.clone().into(), at })
            })
            // Its name begins where that of a folder does.
            .when(!is_result, |this| this.child(div().flex_none().size(wide(16.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(card.name.clone()))
                    .children(text.map(|text| div().text_caption(&style).truncate().child(text))),
            )
            .when(is_result, |this| {
                this.child(seen_by_icon(card.of).size(px(12.)).flex_none().text_color(c.text_tertiary))
            })
            .children(seen_by_few)
            .when(subject.open() > 0, |this| this.child(badge(subject.open() as usize, &style)))
            .into_any_element()
    }

    fn results(&self, words: &str, lines: &mut Lines, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let subjects = self.pages.read(cx).subjects();
        let found = self.found.as_ref().map_or(&[][..], |(_, found)| found);
        let all = results(&subjects, words, found);
        if all.is_empty() {
            let is_done = self.found.as_ref().is_some_and(|(known, _)| known == words);
            let style = cx.style();
            let nothing = div().px(px(10.)).py(px(8.)).text_caption(&style).child("No results");
            return if is_done { vec![nothing.into_any_element()] } else { Vec::new() };
        }
        // Whoever looks for one of these in the wiki finds it all the same, and sees that it's somewhere else.
        let (told, known): (Vec<_>, Vec<_>) = all.into_iter().partition(|(subject, _)| subject.tells_the_assistant());
        let heading = (!told.is_empty()).then(|| side_heading("Instructions and skills", cx).into_any_element());
        let mut line = |(subject, text): (&Subject, String)| {
            lines.push((Line::To(first(subject)), subject.main().name.clone().into()));
            self.line(subject, 0, Some(text), cx)
        };
        let mut rows: Vec<_> = known.into_iter().map(&mut line).collect();
        rows.extend(heading);
        rows.extend(told.into_iter().map(&mut line));
        rows
    }
}

/// Where a page begins.
fn first(subject: &Subject) -> Here {
    Here::Page(subject.main().of, subject.main().id)
}

impl Render for WikiPages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tell(window, cx);
        let shown: AnyView = match &self.shown {
            Shown::Overview(shown) => shown.clone().into(),
            Shown::Memories(shown) => shown.clone().into(),
            Shown::Tables(shown) => shown.clone().into(),
            Shown::Table(shown) => shown.clone().into(),
            Shown::Page(shown) => shown.clone().into(),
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
            .on_action(cx.listener(|this, _: &Print, _, cx| {
                if let Shown::Page(page) = &this.shown
                    && let Some(subject) = page.read(cx).subject(cx)
                {
                    print_page(&subject, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindInWiki, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .child(with_list(list, page, AfterClick::Goes, window, cx))
    }
}
