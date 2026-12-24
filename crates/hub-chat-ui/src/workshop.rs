//! The Workshop: where people make things together with the AI, in folders on their own computers. A project is a folder
//! with everything that was said about it. For somebody who never wrote a program it is a place to ask for one.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, Entity, Pixels, SharedString, Window, div, px};
use hub_app::{Loaded, ask_folder, go_to_and, keep_in};
use hub_client::protocol::ai::{Computer, Content, Conversation, ConversationChange, ConversationState};
use hub_ui::{
    ActiveStyle, Beside, Button, Edge, FileIcon, Icon, NameForm, Picked, StyledText, ask_name, close_dialog, open_menu,
    side, side_title,
};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    WORKSHOP,
    hands::{self, Hands, name},
    look,
    page::{Assistant, LEAST, Place},
    preview::{Closed, Preview},
};

/// How wide the page beside a conversation can be.
const NARROWEST: f32 = 400.;
const WIDEST: f32 = 1100.;
const LIST: f32 = 268.;
/// So many conversations of a project are listed.
const LATEST: usize = 8;

/// The page in a window. The work is done by [`Assistant`].
pub struct Workshop {
    page: Entity<Assistant>,
}

impl Workshop {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| {
            let page = cx.new(|cx| Assistant::shown(Place::Workshop, window, cx));
            // The project that somebody worked on last.
            page.update(cx, |page, cx| {
                page.follow_the_ai(cx);
                let last = Hands::of_the_ai(cx).read(cx).folders.mine().into_iter().next();
                page.computer = last.map(|last| hands::computer(&last, cx));
            });
            Self { page }
        })
    }
}

impl Render for Workshop {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.page.clone()
    }
}

/// Shows a conversation there.
pub fn show(id: Uuid, cx: &mut App) {
    let then = move |window: &mut Window, cx: &mut App| {
        let page = Workshop::of(window, cx).read(cx).page.clone();
        page.update(cx, |page, cx| page.show(id, cx));
    };
    go_to_and(WORKSHOP.id, then, cx);
}

/// Begins something new in a folder.
pub fn begin_in(computer: Computer, cx: &mut App) {
    let then = move |window: &mut Window, cx: &mut App| {
        let page = Workshop::of(window, cx).read(cx).page.clone();
        page.update(cx, |page, cx| {
            page.start_new(Some(computer), cx);
            page.write(window, cx);
        });
    };
    go_to_and(WORKSHOP.id, then, cx);
}

pub fn list_room(window: &Window, cx: &App) -> f32 {
    hub_ui::list_room("projects", LIST, window, cx)
}

/// A folder, and what was said about it.
struct Project {
    computer: Computer,
    conversations: Vec<Conversation>,
}

impl Assistant {
    /// First the folders on this computer, with the last one that was chosen at the top, and then those on others.
    fn known_projects(&self, cx: &mut Context<Self>) -> Vec<Project> {
        let mine = Hands::of_the_ai(cx).read(cx).folders.mine();
        let mine = mine.iter().map(|chosen| hands::computer(chosen, cx));
        let mut all: Vec<Project> =
            mine.map(|computer| Project { computer, conversations: Vec::new() }).collect::<Vec<_>>();
        for conversation in self.all() {
            let Some(computer) = &conversation.computer else { continue };
            let is_it = |project: &&mut Project| project.computer.is_same_place(computer);
            match all.iter_mut().find(is_it) {
                Some(project) => project.conversations.push(conversation.clone()),
                None => all.push(Project { computer: computer.clone(), conversations: vec![conversation.clone()] }),
            }
        }
        all
    }

    pub(crate) fn project_name(&self, cx: &App) -> SharedString {
        self.computer(cx).map_or(WORKSHOP.name.into(), |computer| name(&computer.folder))
    }

    /// The list at the side.
    pub(crate) fn projects(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let projects = self.known_projects(cx);
        let new = Button::icon_only("new-project", Icon::Add, "New project").on_click(cx.listener(
            |this, event: &gpui_kit::ClickEvent, window, cx| this.offer_projects(event.position(), window, cx),
        ));
        let is_waiting = matches!(self.conversations, Loaded::Loading);
        let nothing = (projects.is_empty() && !is_waiting).then(|| {
            let words =
                "Each project is a folder on your computer. They are listed here with everything you talked about.";
            div().px(px(10.)).py(px(4.)).text_caption(&style).text_color(c.text_tertiary).child(words)
        });
        let lines: Vec<_> = projects.iter().map(|project| self.project(project, cx)).collect();
        let list = div().size_full().flex().flex_col().child(side_title(WORKSHOP.name, new, window, cx)).child(
            div()
                .id("projects")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .pb(px(10.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(nothing)
                .children(lines),
        );
        side("projects", Edge::Left, LIST, list, cx).into_any_element()
    }

    fn project(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let computer = &project.computer;
        let folder = computer.folder.clone();
        let is_here = hands::is_here(computer, cx);
        let is_open = self.computer(cx).is_some_and(|open| open.is_same_place(computer));
        // The one somebody works on shows its conversations, and the others show what needs a look.
        let place_id = format!("{}-{folder}", computer.device_id);
        let shows_all = is_open && !self.folded.contains(&place_id);
        let needs_a_look = |one: &&Conversation| one.state != ConversationState::Idle;
        let shown: Vec<_> = match shows_all {
            true => project.conversations.iter().take(LATEST).collect(),
            false => project.conversations.iter().filter(needs_a_look).collect(),
        };
        let selected = self.open.as_ref().and_then(|open| open.read(cx).id);
        let lines: Vec<_> = shown.into_iter().map(|one| self.line(one, selected, cx)).collect();
        let group = SharedString::from(format!("project-{place_id}"));
        let place = (!is_here)
            .then(|| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(computer.name.clone()));
        let add = {
            let computer = computer.clone();
            Button::icon_only(SharedString::from(format!("begin-{place_id}")), Icon::Compose, "New conversation")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.start_new(Some(computer.clone()), cx);
                    this.write(window, cx);
                }))
        };
        let (enter, about) = (computer.clone(), computer.clone());
        let ids: Vec<Uuid> = project.conversations.iter().map(|one| one.id).collect();
        let head = div()
            .id(SharedString::from(format!("folder-{place_id}")))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(9.))
            .h(px(32.))
            .px(px(10.))
            .rounded(style.metrics.control_radius)
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                if is_open {
                    this.fold(&place_id, cx);
                } else {
                    this.start_new(Some(enter.clone()), cx);
                    this.write(window, cx);
                }
            }))
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.project_menu(about.clone(), ids.clone(), event.position, window, cx);
                }),
            )
            .child(FileIcon::folder())
            .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(name(&folder)))
            .children(place)
            .child(
                div()
                    .absolute()
                    .right(px(2.))
                    .opacity(0.)
                    .group_hover(group, |this| this.opacity(1.))
                    .child(div().rounded(px(6.)).bg(c.flyout).child(add)),
            );
        let lines = div().flex().flex_col().gap(px(1.)).pl(px(16.)).children(lines);
        let lines = hub_ui::smooth(SharedString::from(format!("lines-{folder}"))).child(lines);
        div().flex().flex_col().pt(px(4.)).child(head).child(lines).into_any_element()
    }

    fn fold(&mut self, project: &str, cx: &mut Context<Self>) {
        if !self.folded.remove(project) {
            self.folded.insert(project.to_owned());
        }
        cx.notify();
    }

    fn project_menu(
        &self,
        computer: Computer,
        conversations: Vec<Uuid>,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_here = hands::is_here(&computer, cx);
        let mut options = vec![Picked::from("New conversation").icon(Icon::Compose)];
        if is_here {
            options.push(Picked::from("Open the folder").icon(Icon::Folder));
        }
        let away = Picked::from("Put away").icon(Icon::Archive).note("The folder and its files stay").divided();
        options.push(away);
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match (index, is_here) {
                (0, _) => {
                    this.start_new(Some(computer.clone()), cx);
                    this.write(window, cx);
                }
                (1, true) => cx.open_with_system(Path::new(&computer.folder)),
                _ => this.put_away(&computer, &conversations, cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }

    /// Takes a project out of the list. It comes back when somebody opens its folder again.
    fn put_away(&mut self, computer: &Computer, conversations: &[Uuid], cx: &mut Context<Self>) {
        if hands::is_here(computer, cx) {
            let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
            if let Err(error) = folders.forget(Path::new(&computer.folder)) {
                tracing::warn!("The folder cannot be forgotten: {error}");
            }
        }
        for id in conversations {
            self.change(*id, ConversationChange { archived: Some(true), ..Default::default() }, cx);
        }
        if self.computer(cx).is_some_and(|open| open.is_same_place(computer)) {
            self.start_new(None, cx);
            self.computer = None;
        }
        cx.notify();
    }

    fn offer_projects(&self, at: gpui_kit::Point<gpui_kit::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let options = vec![
            Picked::from("Make something new").icon(Icon::Sparkle).note("In a new folder with a name you choose"),
            Picked::from("Open a folder").icon(Icon::Folder).note("Work on something that you have already"),
        ];
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match index {
                0 => this.make_project(window, cx),
                _ => this.open_folder(window, cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }

    fn open_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = ask_folder("Choose a folder to work in", window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(folder) = chosen.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.enter(&folder, window, cx));
        })
        .detach();
    }

    fn enter(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(computer) = hands::choose(folder, cx) {
            self.start_new(Some(computer), cx);
            self.write(window, cx);
        }
    }

    fn make_project(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        // The question has a window of its own, and afterwards the person goes on writing in this one.
        let here = window.window_handle();
        let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
            NameForm::new("What should it be called?", "Create", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let folder = match new_folder(&name) {
                    Ok(folder) => folder,
                    Err(error) => {
                        hub_app::failure(&hub_client::Error::Disk(Arc::new(error)), cx);
                        return;
                    }
                };
                let _ = here.update(cx, |_, window, cx| {
                    window.activate_window();
                    this.update(cx, |this, cx| this.enter(&folder, window, cx))
                });
            })
        };
        ask_name("New project", make, window, cx);
    }

    /// Shows the pages that the AI opens, as soon as it does.
    fn follow_the_ai(&mut self, cx: &mut Context<Self>) {
        let mut opened = Hands::of_the_ai(cx).read(cx).works.pages().opened();
        cx.spawn(async move |this, cx| {
            loop {
                let conversation = match opened.recv().await {
                    Ok(conversation) => conversation,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let told = this.update(cx, |this, cx| {
                    // Somebody who has closed it knows where to find it.
                    if !this.unwatched.contains(&conversation) {
                        this.previewed.entry(conversation).or_default();
                    }
                    let open = this.preview.as_ref().filter(|open| open.read(cx).conversation == conversation);
                    if let Some(open) = open.cloned() {
                        open.update(cx, Preview::come_back);
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn open_id(&self, cx: &App) -> Option<Uuid> {
        self.open.as_ref()?.read(cx).id
    }

    pub(crate) fn show_page(&mut self, address: String, cx: &mut Context<Self>) {
        if let Some(id) = self.open_id(cx) {
            self.unwatched.remove(&id);
            self.previewed.insert(id, Some(address));
            cx.notify();
        }
    }

    fn close_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.open_id(cx) {
            self.previewed.remove(&id);
            self.unwatched.insert(id);
            cx.notify();
        }
    }

    /// Shows or closes the page, where there is one.
    pub(crate) fn preview_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let id = self.open_id(cx)?;
        let computer = self.computer(cx).filter(|computer| hands::is_here(computer, cx))?.clone();
        let is_shown = self.previewed.contains_key(&id);
        let is_open = Hands::of_the_ai(cx).read(cx).works.pages().view(id).is_some();
        if !is_shown && !is_open && !Path::new(&computer.folder).join("index.html").is_file() {
            return None;
        }
        let name = if is_shown { "Close the page" } else { "Show the page" };
        Some(Button::icon_only("preview", Icon::Eye, name).selected(is_shown).on_click(cx.listener(
            move |this, _, _, cx| {
                if is_shown {
                    return this.close_preview(cx);
                }
                this.unwatched.remove(&id);
                this.previewed.insert(id, (!is_open).then(|| "index.html".into()));
                cx.notify();
            },
        )))
    }

    /// Puts the page that the AI makes beside the conversation.
    pub(crate) fn with_preview(
        &mut self,
        talk: AnyElement,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = self.open_id(cx);
        let shown = id.filter(|id| self.previewed.contains_key(id)).zip(self.computer(cx).cloned());
        if let Some((id, computer)) = &shown {
            let address = self.previewed.get_mut(id).and_then(Option::take);
            match self.preview.as_ref().filter(|open| open.read(cx).conversation == *id).cloned() {
                Some(open) => {
                    if let Some(address) = address {
                        open.update(cx, |open, cx| open.open(address, cx));
                    }
                }
                None => {
                    let folder = PathBuf::from(&computer.folder);
                    let preview = cx.new(|cx| Preview::new(*id, &folder, address, window, cx));
                    cx.subscribe(&preview, |this, _, _: &Closed, cx| this.close_preview(cx)).detach();
                    self.preview = Some(preview);
                }
            }
        }
        let is_resting = self.open.as_ref().is_some_and(|open| !open.read(cx).is_working());
        if let Some(preview) = self.preview.clone().filter(|_| is_resting) {
            preview.update(cx, Preview::is_theirs);
        }
        // The conversation keeps what it needs, and the page gets the rest.
        let usual = (room.as_f32() - LEAST).clamp(NARROWEST, WIDEST);
        let beside = Beside::new("preview", shown.is_some(), usual, LEAST, room, window, cx);
        if !beside.is_there() && shown.is_none() {
            self.preview = None;
        }
        let this = cx.weak_entity();
        let away = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, Self::close_preview);
        };
        beside.lay(talk, self.preview.clone(), away, cx)
    }

    /// Shows the folder itself.
    pub(crate) fn folder_button(&self, cx: &Context<Self>) -> Option<Button> {
        let computer = self.computer(cx).filter(|computer| hands::is_here(computer, cx))?;
        let folder = PathBuf::from(&computer.folder);
        let button = Button::icon_only("show-folder", Icon::Folder, "Open the folder");
        Some(button.on_click(move |_, _, cx| cx.open_with_system(&folder)))
    }

    /// What is there before anything was said about a project.
    pub(crate) fn begin_here(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = |title: SharedString, note: &'static str| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .text_center()
                .child(div().text_title(&style).child(title))
                .child(
                    div()
                        .max_w(px(480.))
                        .text_size(look::text_size(&style))
                        .line_height(look::line_height(&style))
                        .text_color(style.colors.text_secondary)
                        .child(note),
                )
        };
        let (title, note) = match self.computer(cx) {
            Some(computer) => (
                name(&computer.folder),
                "Say what you want to have, in your own words. I write the files, try them out, and you can undo \
                 everything.",
            ),
            None => (
                "What do you want to make?".into(),
                "A page for a birthday, a game for the kids, a program that sorts your invoices. Begin with a new \
                 project, or open a folder with something that you have already.",
            ),
        };
        let start = self.computer(cx).is_none().then(|| {
            div()
                .flex()
                .gap(px(10.))
                .child(
                    Button::new("make", "New project")
                        .icon(Icon::Add)
                        .primary()
                        .large()
                        .on_click(cx.listener(|this, _, window, cx| this.make_project(window, cx))),
                )
                .child(
                    Button::new("open", "Open a folder")
                        .icon(Icon::Folder)
                        .large()
                        .on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx))),
                )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .px(px(24.))
            .pb(px(32.))
            .gap(px(22.))
            .child(WORKSHOP.icon.size(px(64.)))
            .child(words(title, note))
            .children(start)
            .into_any_element()
    }

    /// Something to begin with, which can be said with a click.
    pub(crate) fn things_to_make(&self, cx: &mut Context<Self>) -> AnyElement {
        const NEW: [(&str, &str); 4] = [
            ("A web page", "Make a beautiful web page. Ask me first what it is about and who it is for."),
            ("A small game", "Make a small game that we can play on this computer. Suggest three ideas first."),
            ("Something useful", "Make a small program that saves me some work. Ask me what I do over and over again."),
            ("Surprise me", "Make something small and delightful that I would not expect, and show it to me."),
        ];
        const THERE: [(&str, &str); 4] = [
            ("What is this?", "Look around and tell me what this is, how it is built, and how to run it."),
            ("Try it out", "Get this running on this computer, and tell me how I can see it."),
            ("Find problems", "Look for mistakes in here. Show me the most important ones before you change anything."),
            ("Make it better", "What would make this much better? Suggest a few things, the best one first."),
        ];
        let Some(computer) = self.computer(cx) else { return div().into_any_element() };
        // Nothing was said about it, so whether there are files decides. Another computer cannot be asked for that.
        let is_new = hands::is_here(computer, cx) && is_empty(Path::new(&computer.folder));
        let style = cx.style();
        let c = &style.colors;
        let ideas = if is_new { NEW } else { THERE };
        let ideas = ideas.into_iter().map(|(name, words)| {
            div()
                .id(name)
                .flex()
                .items_center()
                .h(px(36.))
                .px(px(16.))
                .rounded_full()
                .border_1()
                .border_color(c.control_border)
                .bg(c.control)
                .text_body(&style)
                .text_color(c.text_secondary)
                .cursor_pointer()
                .hover(|this| this.bg(c.control_hover).text_color(c.text))
                .active(|this| this.bg(c.control_pressed))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.say(vec![Content::Text { text: words.into() }], cx);
                    this.write(window, cx);
                }))
                .child(name)
        });
        div().flex().flex_wrap().justify_center().gap(px(8.)).children(ideas.collect::<Vec<_>>()).into_any_element()
    }
}

fn is_empty(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut files| files.next().is_none())
}

/// A folder of its own among the documents. If there is one with that name already it is meant.
fn new_folder(name: &str) -> std::io::Result<PathBuf> {
    // Windows does not take these, and neither a point at the end.
    let is_bad = |letter: char| letter.is_control() || r#"<>:"/\|?*"#.contains(letter);
    let name: String = name.chars().map(|letter| if is_bad(letter) { ' ' } else { letter }).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = match name.trim_matches(['.', ' ']) {
        "" => "New project",
        name => name,
    };
    let documents = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
    let folder = documents.join("Workshop").join(name);
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}
