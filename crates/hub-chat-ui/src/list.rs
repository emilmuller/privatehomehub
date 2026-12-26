//! What stands beside the chat in the window of the assistant: a button for a new chat, the projects with their chats, all
//! other chats, and the tasks. The field at the top finds chats by their names and by what was said in them.

use std::{cell::RefCell, collections::HashSet, ops::Range, time::Duration};

use gpui_kit::component::{
    input::{InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, ExternalPaths, FontWeight, HighlightStyle, MouseButton,
    MouseDownEvent, Pixels, Point, SharedString, Stateful, Subscription, Task, Window, div, px,
};
use hub_app::{Account, failure, online, show as show_thing};
use hub_client::{
    Error, Session,
    protocol::{
        ai::{Conversation, ConversationChange, ConversationKind, ConversationState},
        projects::Project,
        search::{Find, Found},
    },
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Edge, Field, Icon, ListKey, ListKeys, OnGlass, Picked, Scrolls, Side, Style,
    StyledText, Sure, Tools, fold_arrow, glass, high, in_order, main_row, name_and_time, open_menu, side, side_heading,
    side_item, side_title, smooth,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    ASSISTANT,
    assistant::Assistant,
    days::short_time,
    hands, jobs,
    page::{self, Page, Place, Shown, thing_of},
    project,
};

pub const NAME: &str = "assistant-list";
pub const WIDTH: f32 = 276.;

/// How long nobody types before the hub is asked. Names are searched here and at once.
const PAUSE: Duration = Duration::from_millis(140);

/// So many chats are listed until somebody wants to see more.
const AT_FIRST: usize = 30;
const IN_A_PROJECT: usize = 6;

/// Letters shown around a word that was found.
const BEFORE: usize = 14;
const SHOWN: usize = 62;

/// A row of the list that somebody can select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Project(Uuid),
    Chat(Uuid),
}

/// What people are doing with the list.
pub struct List {
    pub keys: ListKeys,
    /// The rows as they were just drawn, with their names.
    pub rows: RefCell<Vec<(Row, SharedString)>>,
    field: Option<(Entity<InputState>, Subscription)>,
    /// What was said, for the words that are in the field.
    found: Vec<Found>,
    /// Whether the hub has answered for these words.
    is_done: bool,
    looking: Option<Task<()>>,
    naming: Option<(Uuid, Entity<InputState>, Subscription)>,
    /// The projects whose chats are listed under them.
    pub(crate) unfolded: HashSet<Uuid>,
    /// Those of them where somebody wants to see all.
    shows_all_of: HashSet<Uuid>,
    /// How many chats are listed. None as long as nobody asked for more.
    shows: Option<usize>,
    shows_archive: bool,
}

/// Stands on a chat that waits for an answer. It is a sign and not another dot, because a dot says that something is new.
pub fn waits(style: &Style) -> impl IntoElement + use<> {
    Icon::Named("reply").size(px(14.)).flex_none().text_color(style.colors.accent_text)
}

impl List {
    pub fn new(cx: &mut App) -> Self {
        Self {
            keys: ListKeys::new(cx),
            rows: RefCell::default(),
            field: None,
            found: Vec::new(),
            is_done: false,
            looking: None,
            naming: None,
            unfolded: HashSet::new(),
            shows_all_of: HashSet::new(),
            shows: None,
            shows_archive: false,
        }
    }

    fn words(&self, cx: &App) -> Vec<String> {
        self.field.as_ref().map(|(field, _)| words(&field.read(cx).value())).unwrap_or_default()
    }
}

/// A chat on its way to a project.
#[derive(Clone)]
struct DraggedChat {
    id: Uuid,
    title: SharedString,
}

impl Render for DraggedChat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(32.))
            .max_w(px(240.))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .on_glass(glass(style.metrics.control_radius).high(1.6))
            .font_family(style.text_font.clone())
            .text_body(&style)
            .child(Icon::Comment.size(px(16.)).flex_none().text_color(c.text_secondary))
            .child(div().truncate().child(self.title.clone()))
    }
}

/// A click in the list leads somewhere, so where there is no room for it, it goes away after one. Not after these.
fn stays(content: impl IntoElement) -> Stateful<Div> {
    div().id("stays").on_click(|_, _, cx| cx.stop_propagation()).child(content)
}

impl Page {
    pub(crate) fn selected(&self, cx: &App) -> Option<Row> {
        match self.shown {
            Shown::Start(project) => project.map(Row::Project),
            _ => self.open_id(cx).map(Row::Chat),
        }
    }

    pub(crate) fn select(&mut self, row: &Row, cx: &mut Context<Self>) {
        match row {
            Row::Project(id) => self.start(Some(*id), cx),
            Row::Chat(id) => self.show(*id, cx),
        }
    }

    fn on_list_key(&mut self, key: &ListKey<Row>, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            ListKey::Select(row) => self.select(row, cx),
            ListKey::Open(_) => self.write(window, cx),
            ListKey::Rename(Row::Chat(id)) => self.rename(*id, window, cx),
            ListKey::Rename(Row::Project(id)) => self.rename_project(*id, window, cx),
            ListKey::Delete(Row::Chat(id)) => self.delete(*id, window, cx),
            ListKey::Delete(Row::Project(id)) => self.delete_project(*id, window, cx),
            ListKey::Unfold(Row::Project(id)) => {
                self.list.unfolded.insert(*id);
            }
            ListKey::Fold(Row::Project(id)) => {
                self.list.unfolded.remove(id);
            }
            ListKey::Fold(Row::Chat(id)) => {
                if let Some(project) = self.assistant.read(cx).conversation(*id).and_then(|chat| chat.project) {
                    self.start(Some(project), cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Side {
        let field = self.find_field(window, cx);
        let words = self.list.words(cx);
        self.list.rows.take();
        let running = self.jobs(cx).read(cx).running(cx);
        let lines = if words.is_empty() { self.all_lines(cx) } else { self.found_lines(&words, cx) };
        let style = cx.style();
        let c = style.colors.clone();
        let new = Button::new("new-chat", "New chat").icon(Icon::Compose).wide().on_click(cx.listener(
            |this, _, window, cx| {
                this.start(None, cx);
                this.write(window, cx);
            },
        ));
        let count = (running > 0).then(|| running.to_string().into());
        let is_here = matches!(self.shown, Shown::Tasks);
        let tasks = side_item("tasks", Icon::Clock, jobs::NAME, count, is_here, cx)
            .on_click(cx.listener(|this, _, _, cx| this.show_tasks(cx)));
        let (rows, here, keys) = (self.list.rows.borrow().clone(), self.selected(cx), &self.list.keys);
        let on_key = || {
            let on_key = cx.listener(Self::on_list_key);
            move |key: ListKey<Row>, window: &mut Window, cx: &mut App| on_key(&key, window, cx)
        };
        let clear = cx.listener(|this, (): &(), window, cx| {
            if let Some((field, _)) = &this.list.field {
                field.update(cx, |field, cx| field.set_value("", window, cx));
                this.find(cx);
            }
        });
        let clear = move |window: &mut Window, cx: &mut App| clear(&(), window, cx);
        let field = keys.field_over(stays(field), rows.clone(), on_key(), clear);
        let list = div()
            .size_full()
            .flex()
            .flex_col()
            .child(side_title(ASSISTANT.name, Tools::new(), window, cx))
            .child(div().flex_none().px(px(10.)).pb(px(8.)).child(new))
            .child(field.flex_none().px(px(10.)).pb(px(4.)))
            .child(
                keys.over(div(), rows, here.as_ref(), on_key(), cx)
                    .id("chats-and-projects")
                    .track_scroll(keys.scroll())
                    .flex_1()
                    .min_h_0()
                    .scrolls()
                    .px(px(8.))
                    .pb(px(12.))
                    .drag_over::<ExternalPaths>({
                        let dropped = c.selected;
                        move |this, _, _, _| this.bg(dropped)
                    })
                    // A folder that somebody drops here becomes a project.
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        if let Some(folder) = paths.paths().iter().find(|path| path.is_dir()) {
                            let folder = folder.to_string_lossy().into_owned();
                            this.enter(hands::here(cx), folder, None, window, cx);
                        }
                    }))
                    .child(lines),
            )
            .child(div().flex_none().p(px(8.)).border_t_1().border_color(c.divider).child(tasks));
        side(NAME, Edge::Left, WIDTH, list, cx)
    }

    fn all_lines(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let assistant = self.assistant.read(cx);
        if !assistant.is_loaded() {
            return div().into_any_element();
        }
        let projects: Vec<Project> = assistant.projects().cloned().collect();
        let archived = assistant.all_projects().iter().filter(|project| project.archived).count()
            + assistant.archived_chats().count();
        // Those of a project are listed there, and only there.
        let chats: Vec<Conversation> = assistant
            .chats()
            .filter(|chat| assistant.project_of(chat).is_none_or(|project| project.archived))
            .cloned()
            .collect();
        let most = self.list.shows.unwrap_or(AT_FIRST);
        let is_more = chats.len() > most;
        let style = cx.style();
        let quiet = |words: &'static str| {
            div().px(px(10.)).py(px(2.)).text_caption(&style).text_color(style.colors.text_tertiary).child(words)
        };
        let add = Button::icon_only("new-project", Icon::Add, "New project").small().on_click(cx.listener(
            |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.new_project_menu(event.position(), window, cx);
            },
        ));
        let projects_heading = div()
            .flex()
            .items_center()
            .pt(px(6.))
            .child(side_heading("Projects", cx).flex_1().pt(px(4.)))
            .child(div().flex_none().child(add));
        let no_projects =
            projects.is_empty().then(|| quiet("Keep the chats, files and instructions for one topic together."));
        let no_chats = chats.is_empty().then(|| quiet("Your chats are listed here."));
        let lines_of_projects = projects.iter().map(|project| (project.id, self.project_lines(project, cx)));
        let lines_of_projects = in_order("projects", px(1.), lines_of_projects.collect::<Vec<_>>());
        let lines = chats.iter().take(most).map(|chat| (chat.id, self.line(chat, cx)));
        let lines = in_order("in-order", px(1.), lines.collect::<Vec<_>>());
        let more = is_more.then(|| {
            self.quiet_line("more-chats", "Show more", cx).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.list.shows = Some(most + 50);
                cx.notify();
            }))
        });
        let shows_archive = self.list.shows_archive;
        let archive = (archived > 0).then(|| {
            let words = if shows_archive { "Hide archived" } else { "Show archived" };
            self.quiet_line("archive", words, cx).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.list.shows_archive = !shows_archive;
                cx.notify();
            }))
        });
        let archived = (archived > 0 && shows_archive).then(|| self.archived_lines(cx));
        let dropped = style.colors.selected;
        div()
            .flex()
            .flex_col()
            .child(projects_heading)
            .children(no_projects)
            .child(lines_of_projects)
            .child(
                // A chat that is dropped here leaves its project.
                div()
                    .id("chats")
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .rounded(style.metrics.control_radius)
                    .drag_over::<DraggedChat>(move |this, _, _, _| this.bg(dropped))
                    .on_drop(cx.listener(|this, chat: &DraggedChat, _, cx| this.move_chat(chat.id, None, cx)))
                    .child(side_heading("Chats", cx))
                    .children(no_chats)
                    .child(lines)
                    .children(more),
            )
            .children(archive.map(|line| line.mt(px(10.))))
            .child(smooth("archived").children(archived))
            .into_any_element()
    }

    fn quiet_line(&self, id: &'static str, words: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id(id)
            .flex()
            .items_center()
            .h(high(28.))
            .px(px(10.))
            .rounded(style.metrics.control_radius)
            .text_caption(&style)
            .text_color(c.text_secondary)
            .hover(|this| this.bg(c.subtle_hover))
            .child(words)
    }

    fn archived_lines(&self, cx: &mut Context<Self>) -> AnyElement {
        let assistant = self.assistant.read(cx);
        let projects: Vec<Project> =
            assistant.all_projects().iter().filter(|project| project.archived).cloned().collect();
        let chats: Vec<Conversation> = assistant.archived_chats().cloned().collect();
        let projects = projects.iter().map(|project| (project.id, self.project_lines(project, cx)));
        let projects: Vec<_> = projects.collect();
        let chats = chats.iter().map(|chat| (chat.id, self.line(chat, cx)));
        let all = projects.into_iter().chain(chats);
        div().opacity(0.75).child(in_order("archived-in-order", px(1.), all)).into_any_element()
    }

    /// A project, and under it its chats if somebody wants to see them.
    fn project_lines(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let id = project.id;
        let number = id.as_u64_pair().1;
        let chats: Vec<Conversation> = self.assistant.read(cx).chats_of(id).cloned().collect();
        let style = cx.style();
        let c = &style.colors;
        let is_here = matches!(self.shown, Shown::Start(Some(open)) if open == id);
        self.list.rows.borrow_mut().push((Row::Project(id), project.name.clone().into()));
        let is_unfolded = self.list.unfolded.contains(&id);
        // What needs a look can be seen although nobody unfolds it.
        let first = |state| (!is_unfolded).then(|| chats.iter().find(|chat| chat.state == state)).flatten();
        let is_new = !is_unfolded && chats.iter().any(|chat| self.assistant.read(cx).is_new(chat));
        let mark = match (first(ConversationState::Waiting), first(ConversationState::Working)) {
            (Some(_), _) => Some(waits(&style).into_any_element()),
            (_, Some(_)) => {
                Some(AssistantIcon::new(("project-light", number), px(14.)).working(true).into_any_element())
            }
            _ => is_new.then(|| div().size(px(8.)).rounded_full().bg(c.accent).into_any_element()),
        };
        let group = SharedString::from(format!("project-{id}"));
        let fold = div()
            .id(("fold", number))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(4.))
            .text_color(c.text_tertiary)
            .when(chats.is_empty(), |this| this.opacity(0.))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.fold(id, cx);
            }))
            .child(fold_arrow(is_unfolded, px(12.), cx));
        let begin = Button::icon_only(("begin-in", number), Icon::Compose, "New chat").small().on_click(cx.listener(
            move |this, _, window, cx| {
                cx.stop_propagation();
                this.start(Some(id), cx);
                this.write(window, cx);
            },
        ));
        let more = Button::icon_only(("project-more", number), Icon::More, "More").small().on_click(cx.listener(
            move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.project_menu(id, event.position(), window, cx);
            },
        ));
        let whose = (!project.private).then(|| Icon::People.size(px(12.)).flex_none().text_color(c.text_tertiary));
        let dropped = c.selected;
        let head = div()
            .id(("project", number))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(7.))
            .h(high(32.))
            .pl(px(4.))
            .pr(px(10.))
            .map(|this| self.list.keys.row(this, is_here, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                if is_here {
                    cx.stop_propagation();
                    return this.fold(id, cx);
                }
                this.start(Some(id), cx);
                this.write(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.project_menu(id, event.position, window, cx);
                }),
            )
            .drag_over::<DraggedChat>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(move |this, chat: &DraggedChat, _, cx| {
                cx.stop_propagation();
                this.move_chat(chat.id, Some(id), cx);
                this.list.unfolded.insert(id);
            }))
            .child(fold)
            .child(project::sign(project, px(18.)))
            .child(div().min_w_0().truncate().text_body(&style).child(project.name.clone()))
            .children(whose)
            .child(div().flex_1())
            .children(mark.map(|mark| at_rest(group.clone(), mark)))
            .child(tools(group, [begin, more], is_here, cx));
        let all = self.list.shows_all_of.contains(&id);
        let most = if all { chats.len() } else { IN_A_PROJECT };
        let lines = is_unfolded.then(|| {
            let lines = chats.iter().take(most).map(|chat| (chat.id, self.line(chat, cx)));
            in_order("in-order", px(1.), lines.collect::<Vec<_>>())
        });
        let rest = (is_unfolded && chats.len() > most).then(|| {
            self.quiet_line("rest", "Show all", cx).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.list.shows_all_of.insert(id);
                cx.notify();
            }))
        });
        let lines =
            div().id(("rest-of", number)).flex().flex_col().gap(px(1.)).pl(px(22.)).children(lines).children(rest);
        let lines = smooth(("lines", number)).child(lines);
        div().flex().flex_col().child(head).child(lines).into_any_element()
    }

    fn fold(&mut self, project: Uuid, cx: &mut Context<Self>) {
        if !self.list.unfolded.remove(&project) {
            self.list.unfolded.insert(project);
        }
        cx.notify();
    }

    pub(crate) fn line(&self, chat: &Conversation, cx: &mut Context<Self>) -> AnyElement {
        main_row(self.open_id(cx) == Some(chat.id), cx, |cx| self.draw_line(chat, cx))
    }

    fn draw_line(&self, chat: &Conversation, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = chat.id;
        if let Some((_, name, _)) = self.list.naming.as_ref().filter(|(naming, ..)| *naming == id) {
            return stays(Field::new(name, "Name").bare()).px(px(2.)).py(px(2.)).into_any_element();
        }
        self.list.rows.borrow_mut().push((Row::Chat(id), title(&chat.title)));
        let is_here = self.open_id(cx) == Some(id);
        let is_new = !is_here && self.assistant.read(cx).is_new(chat);
        let number = id.as_u64_pair().1;
        let dot = |color| Some(div().flex_none().size(px(8.)).rounded_full().bg(color).into_any_element());
        let mark = match chat.state {
            ConversationState::Working => {
                Some(AssistantIcon::new(("light", number), px(14.)).working(true).into_any_element())
            }
            ConversationState::Waiting => Some(waits(&style).into_any_element()),
            ConversationState::Failed => {
                Some(Icon::Warning.size(px(12.)).text_color(c.waiting_text).into_any_element())
            }
            ConversationState::Idle if is_new => dot(c.accent),
            ConversationState::Idle => None,
        };
        // What the mark is about.
        let needs: Option<SharedString> = match chat.state {
            ConversationState::Waiting => Some(match &chat.asks {
                Some(question) => format!("Waiting for your reply: {question}").into(),
                None => chat.problem.clone().unwrap_or_else(|| "Waiting for your reply".into()).into(),
            }),
            ConversationState::Failed => {
                Some(chat.problem.clone().unwrap_or_else(|| "Stopped with an error".into()).into())
            }
            ConversationState::Working | ConversationState::Idle => None,
        };
        let time = mark.is_none().then(|| {
            let at = short_time(chat.updated_at, &ZonedDateTime::now());
            div().text_caption(&style).text_color(c.text_tertiary).child(at).into_any_element()
        });
        let group = SharedString::from(format!("line-{id}"));
        let more = Button::icon_only(("more", number), Icon::More, "More").small().on_click(cx.listener(
            move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.chat_menu(id, event.position(), window, cx);
            },
        ));
        let title = title(&chat.title);
        let task = (chat.kind == ConversationKind::Task)
            .then(|| Icon::Clock.size(px(14.)).flex_none().text_color(c.text_tertiary));
        let name = div()
            .text_body(&style)
            .text_color(if is_here || is_new { c.text } else { c.text_secondary })
            .when(is_new, |this| this.font_weight(FontWeight::MEDIUM))
            .child(title.clone());
        div()
            .id(("chat", number))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(30.))
            .px(px(10.))
            .map(|this| self.list.keys.row(this, is_here, cx))
            .when_some(needs, |this, needs| {
                this.tooltip(move |window, cx| Tooltip::new(needs.clone()).build(window, cx))
            })
            .on_drag(DraggedChat { id, title }, |chat, _, _, cx| cx.new(|_| chat.clone()))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    return this.open_apart(id, cx);
                }
                this.show(id, cx);
                this.write(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.chat_menu(id, event.position, window, cx);
                }),
            )
            .children(task)
            .child(name_and_time(name, time.map(|time| at_rest(group.clone(), time)), &style).flex_1())
            .children(mark.map(|mark| at_rest(group.clone(), mark)))
            .child(tools(group, [more], is_here, cx))
            .into_any_element()
    }

    // What people do with a chat

    pub(crate) fn chat_menu(&self, id: Uuid, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let assistant = self.assistant.read(cx);
        let Some(chat) = assistant.conversation(id).cloned() else { return };
        let projects: Vec<(Uuid, SharedString)> = assistant
            .projects()
            .filter(|project| chat.project != Some(project.id))
            .map(|project| (project.id, project.name.clone().into()))
            .collect();
        let is_in_one = assistant.project_of(&chat).is_some();
        let mut options = Vec::new();
        let mut deeds = Vec::new();
        let mut add = |option: Picked, deed: Deed| {
            options.push(option);
            deeds.push(deed);
        };
        if self.place != Place::Alone(id) {
            add(Picked::from("Open in new window").icon(Icon::Apart), Deed::Apart);
        }
        add(Picked::from("Rename").icon(Icon::Edit), Deed::Rename);
        add(Picked::from("Move to project").icon(Icon::Named("move")).divided(), Deed::Move);
        if is_in_one {
            add(Picked::from("Remove from project").icon(Icon::Close), Deed::TakeOut);
        }
        let (archive, words) = if chat.archived { (false, "Restore") } else { (true, "Archive") };
        add(Picked::from(words).icon(Icon::Archive).divided(), Deed::Archive(archive));
        add(Picked::from("Delete").icon(Icon::Delete), Deed::Delete);
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match deeds[index] {
                Deed::Apart => this.open_apart(id, cx),
                Deed::Rename => this.rename(id, window, cx),
                Deed::Move => this.choose_project(id, projects.clone(), at, window, cx),
                Deed::TakeOut => this.move_chat(id, None, cx),
                Deed::Archive(archived) => this.archive(id, archived, cx),
                Deed::Delete => this.delete(id, window, cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }

    fn choose_project(
        &self,
        chat: Uuid,
        projects: Vec<(Uuid, SharedString)>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut options: Vec<Picked> = Vec::new();
        for (place, (id, name)) in projects.iter().enumerate() {
            let known = self.assistant.read(cx).project(*id);
            let icon =
                if known.is_some_and(|project| project.computer.is_some()) { Icon::Folder } else { Icon::Comment };
            let one = Picked::from(name.clone()).icon(icon);
            options.push(if place == 0 { one.heading("Move to") } else { one });
        }
        options.push(Picked::from("New project").icon(Icon::Add).divided());
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match projects.get(index) {
                Some((project, _)) => {
                    this.move_chat(chat, Some(*project), cx);
                    this.list.unfolded.insert(*project);
                }
                None => this.ask_new_project("".into(), project::Folder::None, Some(chat), window, cx),
            });
        };
        // The menu before it is still closing.
        window.defer(cx, move |window, cx| open_menu(at, options, on_pick, window, cx));
    }

    /// Puts a chat into a project, or takes it out of the one it is in.
    pub(crate) fn move_chat(&mut self, chat: Uuid, project: Option<Uuid>, cx: &mut Context<Self>) {
        let change = ConversationChange { project: Some(project.unwrap_or_default()), ..Default::default() };
        self.assistant.update(cx, |assistant, cx| assistant.change(chat, change, cx));
    }

    /// Gives a chat a window of its own.
    fn open_apart(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // The same twice, side by side, would be of no use.
        if self.open_id(cx) == Some(id) {
            self.start(None, cx);
        }
        let title = self.assistant.read(cx).title_of(id).unwrap_or_default();
        cx.defer(move |cx| show_thing(thing_of(id, title), cx));
    }

    fn archive(&mut self, id: Uuid, archived: bool, cx: &mut Context<Self>) {
        let change = ConversationChange { archived: Some(archived), ..Default::default() };
        self.assistant.update(cx, |assistant, cx| assistant.change(id, change, cx));
        if archived && self.open_id(cx) == Some(id) && self.place != Place::Alone(id) {
            self.start(None, cx);
        }
    }

    fn rename(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.assistant.read(cx).title_of(id).unwrap_or_default();
        // Without a list there is no line that could become a field.
        if self.place != Place::Window || hub_ui::list_folds(window, cx) {
            let assistant = self.assistant.clone();
            return project::ask_other_name(
                "Rename chat",
                now,
                move |name, cx| {
                    let change = ConversationChange { title: Some(name), ..Default::default() };
                    assistant.update(cx, |assistant, cx| assistant.change(id, change, cx));
                },
                window,
                cx,
            );
        }
        let name = cx.new(|cx| InputState::new(window, cx).default_value(now));
        let done = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.named_so(cx);
                this.write(window, cx);
            }
            InputEvent::Blur => this.named_so(cx),
            _ => {}
        });
        self.list.naming = Some((id, name.clone(), done));
        cx.notify();
        // The menu gives the focus back when it closes, so this has to come after it.
        window.defer(cx, move |window, cx| {
            name.update(cx, |name, cx| {
                name.focus(window, cx);
                name.select_all(window, cx);
            });
        });
    }

    fn named_so(&mut self, cx: &mut Context<Self>) {
        let Some((id, name, _)) = self.list.naming.take() else { return };
        cx.notify();
        let name = name.read(cx).value().trim().to_owned();
        let is_new = self.assistant.read(cx).title_of(id).is_none_or(|title| title != name);
        if !name.is_empty() && is_new {
            let change = ConversationChange { title: Some(name), ..Default::default() };
            self.assistant.update(cx, |assistant, cx| assistant.change(id, change, cx));
        }
    }

    fn delete(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let name = title(&self.assistant.read(cx).title_of(id).unwrap_or_default());
        let assistant = self.assistant.clone();
        let delete = move |cx: &mut App| assistant.update(cx, |assistant, cx| assistant.delete(id, cx));
        let words = format!(
            "This permanently deletes the messages and tasks in “{name}”. Anything the assistant created or \
             remembered stays."
        );
        Sure::ask("Delete this chat?", words, "Delete", "Cancel", delete, window, cx);
    }

    // Finding something

    fn find_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Field {
        let (field, _) = self.list.field.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));
            let changes = cx.subscribe_in(&field, window, |this, field, event, window, cx| match event {
                InputEvent::Change => this.find(cx),
                InputEvent::PressEnter { .. } => {
                    if let Some(first) = this.first_found(cx) {
                        field.update(cx, |field, cx| field.set_value("", window, cx));
                        this.find(cx);
                        this.show(first, cx);
                        this.write(window, cx);
                    }
                }
                _ => {}
            });
            (field, changes)
        });
        Field::new(field, "Search chats").bare().icon(Icon::Search)
    }

    /// Asks the hub what was said with these words or about the same thing.
    fn find(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.list.is_done = false;
        let words = self.list.words(cx).join(" ");
        if words.is_empty() {
            self.list.found.clear();
            self.list.looking = None;
            return;
        }
        let session = Account::session(cx);
        // The one before is dropped, so only the last words count.
        self.list.looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(answer) = this.update(cx, |_, cx| online(cx, async move { was_said(&session, words).await })) else {
                return;
            };
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.list.is_done = true;
                match answer {
                    Ok(found) => this.list.found = found,
                    Err(error) => {
                        failure(&error, cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn first_found(&self, cx: &App) -> Option<Uuid> {
        let words = self.list.words(cx);
        let named = named(self.assistant.read(cx), &words).next().map(|chat| chat.id);
        named.or_else(|| self.list.found.first().map(|found| found.id))
    }

    fn found_lines(&self, words: &[String], cx: &mut Context<Self>) -> AnyElement {
        let assistant = self.assistant.read(cx);
        let chats: Vec<Conversation> = named(assistant, words).take(8).cloned().collect();
        let projects: Vec<Project> = called(assistant, words).take(5).cloned().collect();
        // As they stand below each other.
        let projects: Vec<_> = projects.iter().map(|project| self.project_lines(project, cx)).collect();
        let chats: Vec<_> = chats.iter().map(|one| self.line(one, cx)).collect();
        let places: Vec<_> = self.list.found.iter().map(|found| self.found_place(found, words, cx)).collect();
        let style = cx.style();
        let nothing = chats.is_empty() && projects.is_empty() && places.is_empty() && self.list.is_done;
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .when(!projects.is_empty(), |this| this.child(side_heading("Projects", cx)).children(projects))
            .when(!chats.is_empty(), |this| this.child(side_heading("Chats", cx)).children(chats))
            .when(!places.is_empty(), |this| this.child(side_heading("Found in chats", cx)).children(places))
            .when(nothing, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.))
                        .pt(px(44.))
                        .px(px(20.))
                        .text_center()
                        .text_body(&style)
                        .text_color(style.colors.text_tertiary)
                        .child(Icon::Search.size(px(20.)))
                        .child("No results"),
                )
            })
            .into_any_element()
    }

    /// Something that was said, with the words that were searched for lit up.
    fn found_place(&self, found: &Found, words: &[String], cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (text, lit) = excerpt(&found.text, words);
        let light = HighlightStyle {
            color: Some(c.accent_text),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let text = gpui_kit::StyledText::new(text).with_highlights(lit.into_iter().map(|range| (range, light)));
        let (chat, entry) = (found.id, found.part_id);
        div()
            .id(("place", chat.as_u64_pair().1))
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(10.))
            .py(px(8.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(cx.listener(move |this, _, _, cx| match entry {
                Some(entry) => this.show_place(chat, entry, cx),
                None => this.show(chat, cx),
            }))
            .child(div().truncate().text_body(&style).child(title(&found.title)))
            .child(div().text_caption(&style).text_color(c.text_secondary).line_clamp(2).child(text))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum Deed {
    Apart,
    Rename,
    Move,
    TakeOut,
    Archive(bool),
    Delete,
}

/// What the end of a row shows until the pointer is over it and its buttons take the place.
fn at_rest(group: SharedString, mark: AnyElement) -> Div {
    div().flex_none().group_hover(group, |this| this.opacity(0.)).child(mark)
}

/// Buttons at the end of a row, which are there while the pointer is over it.
fn tools<const N: usize>(group: SharedString, buttons: [Button; N], is_here: bool, cx: &App) -> Div {
    let c = &cx.style().colors;
    // They cover the end of a long name, on the ground that the row has.
    let ground = if is_here { c.here } else { c.flyout };
    div()
        .absolute()
        .right(px(3.))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .opacity(0.)
        .group_hover(group, |this| this.opacity(1.))
        .child(div().flex().rounded(px(6.)).bg(ground).children(buttons))
}

/// Those whose name has all of the words, also when they were put away.
fn named<'a>(assistant: &'a Assistant, words: &'a [String]) -> impl Iterator<Item = &'a Conversation> {
    let all = assistant.conversations().iter();
    let is_shown = |chat: &&Conversation| matches!(chat.kind, ConversationKind::Chat | ConversationKind::Task);
    all.filter(is_shown).filter(|chat| has(&chat.title, words))
}

fn called<'a>(assistant: &'a Assistant, words: &'a [String]) -> impl Iterator<Item = &'a Project> {
    assistant.all_projects().iter().filter(|project| has(&project.name, words))
}

fn has(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    !words.is_empty() && words.iter().all(|word| name.contains(word))
}

/// Shows a chat, and if there is an entry, the place where it is.
pub fn open(chat: Uuid, entry: Option<Uuid>, cx: &mut App) {
    match entry {
        Some(entry) => page::in_the_window(move |page, _, cx| page.show_place(chat, entry, cx), cx),
        None => page::show(chat, cx),
    }
}

/// Chats in which this was said, or something that means the same.
async fn was_said(session: &Session, text: String) -> Result<Vec<Found>, Error> {
    let find = Find { text, kinds: vec!["conversation".into()], most: 20, ..Find::default() };
    Ok(session.find(&find).await?.finds)
}

pub(crate) fn title(title: &str) -> SharedString {
    match title.trim() {
        "" => "New chat".into(),
        title => title.to_owned().into(),
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

/// A line or two around the first of the words, and where the words are in it.
fn excerpt(text: &str, words: &[String]) -> (String, Vec<Range<usize>>) {
    // Only the words matter here, not how the answer looked.
    let plain: String = text.chars().filter(|letter| !matches!(letter, '*' | '#' | '`' | '|')).collect();
    let plain = plain.split_whitespace().filter(|word| *word != "-").collect::<Vec<_>>().join(" ");
    let first = matches(&plain, words).first().map_or(0, |range| range.start);
    let mut start = plain[..first].char_indices().rev().nth(BEFORE).map_or(0, |(at, _)| at);
    if start > 0 {
        // Begins with a whole word.
        start = plain[start..first].find(' ').map_or(first, |space| start + space + 1);
    }
    let end = plain[start..].char_indices().nth(SHOWN).map_or(plain.len(), |(at, _)| start + at);
    let mut shown = String::new();
    if start > 0 {
        shown.push('…');
    }
    shown.push_str(plain[start..end].trim_end());
    if end < plain.len() {
        shown.push('…');
    }
    let lit = matches(&shown, words);
    (shown, lit)
}

/// Where words begin with one of these, from first to last and without overlaps.
fn matches(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut is_start = true;
    let mut until = 0;
    for (at, letter) in text.char_indices() {
        let begins = is_start && letter.is_alphanumeric() && at >= until;
        is_start = !letter.is_alphanumeric();
        if !begins {
            continue;
        }
        let longest = words.iter().filter_map(|word| begins_with(&text[at..], word)).max();
        if let Some(length) = longest {
            until = at + length;
            found.push(at..until);
        }
    }
    found
}

/// How long the beginning is that is the same as `word`, which is in small letters.
fn begins_with(text: &str, word: &str) -> Option<usize> {
    let mut wanted = word.chars().peekable();
    for (at, letter) in text.char_indices() {
        if wanted.peek().is_none() {
            return Some(at);
        }
        if !letter.to_lowercase().all(|letter| wanted.next() == Some(letter)) {
            return None;
        }
    }
    wanted.peek().is_none().then_some(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_words_that_were_found() {
        let (text, lit) = excerpt("**Leo's** dentist\nis on Tuesday.", &words("TUES dent"));
        assert_eq!(text, "Leo's dentist is on Tuesday.");
        assert_eq!(lit.into_iter().map(|range| &text[range]).collect::<Vec<_>>(), ["dent", "Tues"]);
    }

    #[test]
    fn long_texts_begin_near_the_word() {
        let long = format!("{}æøå the blåbær are ripe {}", "one two three ".repeat(30), "and more ".repeat(40));
        let (text, lit) = excerpt(&long, &words("Blåbær"));
        assert!(text.starts_with('…') && text.ends_with('…') && text.chars().count() < SHOWN + 3, "{text}");
        assert_eq!(&text[lit[0].clone()], "blåbær");
        assert_eq!(excerpt("", &words("a")), (String::new(), vec![]));
        assert_eq!(excerpt("İstanbul", &words("ist")).0, "İstanbul");
    }
}
