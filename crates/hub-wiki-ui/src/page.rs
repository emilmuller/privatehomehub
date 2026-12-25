//! The whole section: all pages in a list on the left, and beside it what somebody looks at.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, FocusHandle, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Subscription, Task, Window, actions, div, px,
};
use hub_app::{
    Account, InTab, Loaded, ToShare, audiences, can_undo, faces, failure, keep_in, online, seen_by, seen_by_icon,
    share, words::many,
};
use hub_client::protocol::{
    Audience, homes,
    search::{Find, Found},
    wiki::{SaveWikiPage, WikiCard, WikiPage},
};
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Field, Icon, Notice, Picked, Scrolls, Side, StyledText, Sure, Tone, badge,
    high, open_menu, search_key, side, side_heading, side_item, side_title, smooth, to_go_to, turns, with_list,
};
use uuid::Uuid;

use crate::{
    LIST, WIKI,
    change::{unchanged, undo},
    editor::{Editor, EditorEvent},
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
            trouble: None,
            told: None,
            focus: cx.focus_handle(),
        };
        this.show(here, window, cx);
        this
    }

    fn card(&self, of: Audience, id: Uuid) -> Option<&WikiCard> {
        self.cards.ready()?.iter().find(|card| card.of == of && card.id == id)
    }

    /// Goes there, unless somebody still has to decide what happens to what they wrote.
    pub fn go(&mut self, here: Here, window: &mut Window, cx: &mut Context<Self>) {
        let Shown::Editor(editor) = &self.shown else { return self.show(here, window, cx) };
        if !editor.read(cx).is_changed(cx) {
            return self.show(here, window, cx);
        }
        let (this, there) = (cx.weak_entity(), window.window_handle());
        let leave = move |cx: &mut App| {
            let this = this.clone();
            let _ = there.update(cx, |_, window, cx| this.update(cx, |this, cx| this.show(here, window, cx)));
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
        self.trouble = None;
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
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The tab and the taskbar say what is shown.
    fn tell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title: SharedString = match self.here {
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
        self.write(None, "", window, cx);
    }

    /// Changes a page, or makes a new one with this name.
    fn write(&mut self, page: Option<Arc<WikiPage>>, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A new page is most likely about something close to what somebody looks at.
        let beside = match self.here {
            Here::Page(of, id) => self.card(of, id).map(|card| (of, card.folder.clone())),
            _ => None,
        };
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
        let content = if words.is_empty() { self.everything(cx) } else { self.results(&words, cx) };
        let search = div()
            .flex_none()
            .px(px(8.))
            .pb(px(8.))
            .child(Field::new(&self.search, "Search the wiki").bare().icon(Icon::Search));
        let content =
            div().size_full().flex().flex_col().child(side_title(WIKI.name, new, window, cx)).child(search).child(
                div()
                    .id("wiki-pages")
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

    fn everything(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let is_reading = !matches!(self.shown, Shown::Editor(_));
        let place = |id: &'static str, icon, name, here: Here, cx: &mut Context<Self>| {
            // One memory is among the others.
            let is_here = std::mem::discriminant(&self.here) == std::mem::discriminant(&here);
            side_item(id, icon, name, None, is_reading && is_here, cx)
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
            let rows = rows(own, self.folded.get(&of).unwrap_or(&none));
            for row in rows {
                all.push(match row {
                    Row::Folder { path, name, depth, is_open } => self.folder(of, path, name, depth, is_open, cx),
                    Row::Page { card, depth } => self.line(card, depth, None, cx),
                });
            }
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
                    .children(faces(of, 14., c.on_pane(c.side), cx)),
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
    ) -> AnyElement {
        let c = cx.style().colors.clone();
        let arrow = if is_open { Icon::ChevronDown } else { Icon::ChevronRight };
        let (folding, shared) = (path.clone(), path.clone());
        side_item(format!("{of}-{path}"), arrow, name, None, false, cx)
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.folder_menu(of, shared.clone(), event.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let folded = this.folded.entry(of).or_default();
                if !folded.remove(&folding) {
                    folded.insert(folding.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// `text` is what fits the words that somebody looks for.
    fn line(&self, card: &WikiCard, depth: usize, text: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let here = Here::Page(card.of, card.id);
        let is_here = self.here == here && !matches!(self.shown, Shown::Editor(_));
        let (held, menu_of) = (card.clone(), card.clone());
        let is_result = text.is_some();
        div()
            .id(card.id)
            .role(gpui_kit::Role::Tab)
            .aria_label(card.name.clone())
            .aria_selected(is_here)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.))
            .min_h(px(30.))
            .pl(px(DEEPER * depth as f32 + 10.))
            .pr(px(10.))
            .when(text.is_some(), |this| this.py(px(5.)))
            .map(|this| to_go_to(this, is_here, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.go(here, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.menu(&menu_of, event.position, window, cx);
                }),
            )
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

    fn menu(&self, card: &WikiCard, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let options = vec![
            Picked::from("Open in new tab").icon(Icon::Named("tab-add")),
            Picked::from("Open in new window").icon(Icon::Apart),
            Picked::from("Share").icon(Icon::Named("share")).divided(),
        ];
        let (here, id) = (Here::Page(card.of, card.id), card.id);
        let title = SharedString::from(card.name.clone());
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let thing = || crate::thing_at(here, title.clone());
            match index {
                0 => hub_app::open_tab(thing(), window, cx),
                1 => hub_app::open_window(thing(), cx),
                _ => share(ToShare::new(homes::WIKI, id, title.clone()), window, cx),
            }
        };
        open_menu(at, options, pick, window, cx);
    }

    /// Shares the pages that are in the folder now. The folder is where they are, and nothing by itself.
    fn folder_menu(&self, of: Audience, path: String, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let cards = self.cards.ready().map_or(&[][..], |cards| cards).iter();
        let folder = search_key(&path);
        let is_in = |card: &&WikiCard| {
            let there = search_key(&card.folder);
            let below = there.strip_prefix(folder.as_str());
            card.of == of && below.is_some_and(|below| below.is_empty() || below.starts_with('/'))
        };
        let pages: Vec<(Uuid, Audience)> = cards.filter(is_in).map(|card| (card.id, card.of)).collect();
        let name = path.rsplit('/').next().unwrap_or_default().to_owned();
        let pick = move |_: usize, window: &mut Window, cx: &mut App| {
            let what = format!("“{name}” ({})", many(pages.len(), "page", "pages"));
            share(ToShare::all(homes::WIKI, pages.clone(), what), window, cx);
        };
        open_menu(at, vec![Picked::from("Share").icon(Icon::Named("share"))], pick, window, cx);
    }

    fn results(&self, words: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        named.chain(found).map(|(card, text)| self.line(card, 0, Some(text), cx)).collect()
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
