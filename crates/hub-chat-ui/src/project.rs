//! Projects in the app: the page of one, and everything that people do with it.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, ClickEvent, Context, Entity, Focusable, FontWeight, MouseButton,
    MouseDownEvent, Pixels, Point, Role, SharedString, Task, WeakEntity, Window, div, px,
};
use hub_app::{Account, ask_for_whom, can_undo, seen_by_icon, seen_by_means, visible_to, words::short_time};
use hub_client::protocol::{
    Audience,
    ai::{Computer, Conversation, ConversationKind, ConversationState},
    projects::{NewProject, Project, ProjectChange},
};
use hub_ui::{
    ActiveStyle, AskName, Asked, AssistantIcon, Button, Field, FileIcon, FormGroup, Icon, IconChoice, Labeled,
    LongField, Notice, PAGE_EDGE, Picked, Picture, Reachable, Scrolls, Segmented, StyledText, Sure, Tone, close_dialog,
    dialog_buttons, dialog_content, form_name, form_row, form_words, high, in_order, menu, open_dialog, open_menu,
    smooth,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    access,
    assistant::{Assistant, Trouble},
    composer::WIDEST,
    details::Details,
    hands::{self, Where},
    list::title,
    page::{Page, Shown},
};

/// Whoever has it gets what stands above the chats.
const SHARED: &str = "All of them can see and change its instructions and files. Chats stay private.";

/// So many chats are listed on the page of a project until somebody wants to see more.
const AT_FIRST: usize = 12;

/// Which folder a new project gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Folder {
    None,
    /// One with its name, on this computer.
    New(Uuid),
    Existing(Uuid, String),
}

/// What somebody works on in a folder is called like the folder.
pub(crate) fn of_folder(computer: Computer) -> NewProject {
    let name = hands::name(&computer.folder).to_string();
    NewProject { name, computer: Some(computer), ..Default::default() }
}

/// What a project looks like wherever its name is.
pub(crate) fn sign(project: &Project, size: Pixels) -> AnyElement {
    match project.icon.as_str() {
        "" => FileIcon::folder().size(size).into_any_element(),
        icon => Picture::new(icon).size(size).into_any_element(),
    }
}

/// Asks for another name, in a dialog that has the one of now in it.
pub(crate) fn ask_other_name(
    title: &'static str,
    now: SharedString,
    act: impl Fn(String, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let save = move |name: String, cx: &mut App| {
        act(name, cx);
        Task::ready(Ok(()))
    };
    AskName::new(title, "Name", "Rename").now(now).ask(save, |(), _, _| {}, window, cx);
}

impl Page {
    // Making one

    pub(crate) fn new_project_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let new = Picked::from("New project").icon(Icon::Add);
        let places = hands::folders_to_pick("New project from a folder", &[], cx)
            .into_iter()
            .map(|(option, place)| (option, Some(place)));
        let (options, picks): (Vec<_>, Vec<_>) = std::iter::once((new, None)).chain(places).unzip();
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match &picks[index] {
                None => this.new_project(window, cx),
                Some(Where::Existing(computer)) => this.open_folder(*computer, window, cx),
                Some(_) => hands::show_computers(cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }

    pub(crate) fn new_project(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_new_project("".into(), Folder::None, None, window, cx);
    }

    fn open_folder(&self, computer: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = hands::pick_folder(computer, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(folder) = chosen.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.enter(computer, folder, None, window, cx));
        })
        .detach();
    }

    /// Asks what a new project is about. The `chat` that it is made for goes along.
    pub(crate) fn ask_new_project(
        &self,
        name: SharedString,
        folder: Folder,
        chat: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = (cx.weak_entity(), window.window_handle());
        let assistant = self.assistant.clone();
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| NewProjectForm::new(name, folder, chat, assistant, page, window, cx));
            let focus = form.read(cx).name.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog("New project", px(520.), make, window, cx);
    }

    // What people do with one

    pub(crate) fn project_menu(&self, id: Uuid, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.assistant.read(cx).project(id).cloned() else { return };
        let me = cx.global::<Account>().me.person.id;
        let is_mine = project.belongs_to(me);
        let folder = project.computer.as_ref().filter(|computer| hands::is_here(computer, cx));
        let folder = folder.map(|computer| PathBuf::from(&computer.folder));
        let mut options = Vec::new();
        let mut deeds = Vec::new();
        let mut add = |option: Picked, deed: Deed| {
            options.push(option);
            deeds.push(deed);
        };
        add(Picked::from("New chat").icon(Icon::Compose), Deed::Begin);
        add(Picked::from("Rename").icon(Icon::Edit), Deed::Rename);
        if is_mine {
            add(Picked::from("Visible to…").icon(seen_by_icon(project.audience)), Deed::Share);
        }
        if let Some(folder) = folder {
            add(Picked::from("Show in folder").icon(Icon::Folder), Deed::Open(folder));
        }
        let words = if project.archived { "Restore" } else { "Archive" };
        add(Picked::from(words).icon(Icon::Archive).divided(), Deed::Archive(!project.archived));
        if is_mine {
            add(Picked::from("Delete").icon(Icon::Delete), Deed::Delete);
        }
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match &deeds[index] {
                Deed::Begin => {
                    this.start(Some(id), cx);
                    this.write(window, cx);
                }
                Deed::Rename => this.rename_project(id, window, cx),
                Deed::Share => {
                    let act = this.lets_others_see(id, cx);
                    ask_for_whom(at, Some(project.audience), act, window, cx);
                }
                Deed::Open(folder) => cx.open_with_system(folder),
                Deed::Archive(archived) => this.archive_project(id, *archived, cx),
                Deed::Delete => this.delete_project(id, window, cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }

    pub(crate) fn rename_project(&self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let assistant = self.assistant.clone();
        let now = assistant.read(cx).project(id).map(|project| project.name.clone().into()).unwrap_or_default();
        let act = move |name: String, cx: &mut App| {
            let change = ProjectChange { name: Some(name), ..Default::default() };
            assistant.update(cx, |assistant, cx| assistant.change_project(id, change, cx));
        };
        ask_other_name("Rename project", now, act, window, cx);
    }

    /// The chats of whoever cannot open it any more stay in their own list.
    fn lets_others_see(&self, id: Uuid, cx: &App) -> impl Fn(Audience, &mut Window, &mut App) + 'static {
        let assistant = self.assistant.clone();
        let was = assistant.read(cx).project(id).map(|project| project.audience);
        move |audience, _, cx| {
            if was == Some(audience) {
                return;
            }
            let show_to = move |audience| ProjectChange { audience, ..Default::default() };
            assistant.update(cx, |assistant, cx| assistant.change_project(id, show_to(Some(audience)), cx));
            can_undo(move |session| async move { session.ai().change_project(id, &show_to(was)).await.map(drop) }, cx);
        }
    }

    fn archive_project(&mut self, id: Uuid, archived: bool, cx: &mut Context<Self>) {
        let change = ProjectChange { archived: Some(archived), ..Default::default() };
        self.assistant.update(cx, |assistant, cx| assistant.change_project(id, change, cx));
        if archived && matches!(self.shown, Shown::Start(Some(open)) if open == id) {
            self.start(None, cx);
        }
    }

    /// One that others have goes away for them as well, so that takes a second click.
    pub(crate) fn delete_project(&self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let assistant = self.assistant.clone();
        let Some(project) = assistant.read(cx).project(id).cloned() else { return };
        let act = move |cx: &mut App| assistant.update(cx, |assistant, cx| assistant.remove_project(id, cx));
        if project.audience == Audience::Private {
            return act(cx);
        }
        let words = "This deletes the project and its instructions for everyone who can see it. Its chats move to \
                     their other chats, and its files stay where they are. You can restore it in Activity for 30 days.";
        Sure::ask(format!("Delete “{}”?", project.name), words, "Delete", "Cancel", act, window, cx);
    }

    // Its page

    /// What belongs to the project whose page is open.
    pub(crate) fn details_of(
        &mut self,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Details> {
        if let Some(details) = self.details.as_ref().filter(|details| details.read(cx).project == project.id) {
            return details.clone();
        }
        let page = cx.weak_entity();
        let details = cx.new(|cx| Details::new(project, self.assistant.clone(), page, window, cx));
        cx.observe(&details, |_, _, cx| cx.notify()).detach();
        self.details = Some(details.clone());
        details
    }

    /// Stands over the field where a chat begins.
    pub(crate) fn project_head(
        &mut self,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = project.id;
        let icon = self.details_of(project, window, cx).read(cx).icon.clone();
        let style = cx.style();
        let c = &style.colors;
        let is_mine = project.belongs_to(cx.global::<Account>().me.person.id);
        let whose = access::of_project(project, cx);
        let whose = if is_mine { whose.on_change(self.lets_others_see(id, cx)) } else { whose };
        let name = div()
            .id("project-name")
            .min_w_0()
            .truncate()
            .px(px(6.))
            .mx(px(-6.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .text_title(&style)
            .as_button(format!("Rename {}", project.name), cx)
            .on_click(cx.listener(move |this, _, window, cx| this.rename_project(id, window, cx)))
            .child(project.name.clone());
        let more =
            Button::icon_only("project-menu", Icon::More, "More").on_click(cx.listener(
                move |this, event: &ClickEvent, window, cx| this.project_menu(id, event.position(), window, cx),
            ));
        let whose = div().flex().child(whose.plain());
        let words = div().flex_1().min_w_0().flex().flex_col().child(name).child(whose);
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .px(PAGE_EDGE)
            .pb(px(18.))
            .child(
                div()
                    .w_full()
                    .max_w(px(WIDEST))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(6.))
                    .child(icon)
                    .child(words)
                    .child(more),
            )
            .into_any_element()
    }

    /// Stands under it. Where there is no room beside the chats, what belongs to the project is here as well.
    pub(crate) fn project_chats(
        &mut self,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_narrow = !self.has_room_beside(window, cx);
        let details = self.details_of(project, window, cx);
        let shows_details = is_narrow && details.read(cx).is_in_front;
        let choice = is_narrow.then(|| {
            let details = details.clone();
            let on_pick = move |index: usize, _: &mut Window, cx: &mut App| {
                details.update(cx, |details, cx| {
                    details.is_in_front = index == 1;
                    cx.notify();
                });
            };
            let choice =
                Segmented::new("chats-or-details", &["Chats", "Instructions and files"], shows_details.into(), on_pick);
            div().flex().pb(px(12.)).child(choice)
        });
        let content = match shows_details {
            true => details.into_any_element(),
            false => self.chats_of_project(project, cx),
        };
        // Others have the project, but nobody else has these chats.
        let is_shared = project.audience != Audience::Private;
        let whose = (is_shared && !shows_details).then(|| {
            let name = div().text_strong(&cx.style()).child("Your chats");
            let chip = access::of_chat(None, cx);
            div().flex().items_center().gap(px(10.)).px(px(6.)).pb(px(8.)).child(name).child(chip)
        });
        div()
            .id("project-chats")
            .size_full()
            .scrolls()
            .flex()
            .flex_col()
            .items_center()
            .px(PAGE_EDGE)
            .pt(px(18.))
            .pb(px(20.))
            .child(div().w_full().max_w(px(WIDEST)).flex().flex_col().children(choice).children(whose).child(content))
            .into_any_element()
    }

    fn chats_of_project(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let chats: Vec<Conversation> = self.assistant.read(cx).lists().of_project(project.id).cloned().collect();
        let style = cx.style();
        let c = &style.colors;
        if chats.is_empty() {
            let ideas = project.computer.as_ref().map(|computer| self.things_to_make(computer, cx));
            let words = "No chats yet. Chats that you start here use the project's instructions and files.";
            let words = div().px(px(6.)).text_body(&style).text_color(c.text_tertiary).child(words);
            let words = ideas.is_none().then_some(words);
            return div().flex().flex_col().children(words).children(ideas).into_any_element();
        }
        let all = self.details.as_ref().is_some_and(|details| details.read(cx).shows_all_chats);
        let most = if all { chats.len() } else { AT_FIRST };
        let rows: Vec<_> = chats.iter().take(most).map(|chat| (chat.id, self.chat_row(chat, cx))).collect();
        let more = (chats.len() > most).then(|| {
            Button::new("all-chats", "Show all").on_click(cx.listener(|this, _, _, cx| {
                if let Some(details) = &this.details {
                    details.update(cx, |details, _| details.shows_all_chats = true);
                }
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_col()
            .child(in_order("chats", px(1.), rows))
            .children(more.map(|more| div().flex().pt(px(8.)).child(more)))
            .into_any_element()
    }

    /// A chat to go on with, on a page where there is more room than in the list.
    pub(crate) fn chat_row(&self, chat: &Conversation, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = chat.id;
        let number = id.as_u64_pair().1;
        let is_new = self.assistant.read(cx).lists().is_new(chat);
        let icon = if chat.kind == ConversationKind::Task { Icon::Clock } else { Icon::Comment };
        let icon = icon.size(px(16.)).text_color(c.text_tertiary).into_any_element();
        let time = || short_time(chat.updated_at, &ZonedDateTime::now()).into();
        let (front, state): (AnyElement, SharedString) = match chat.state {
            ConversationState::Working => {
                (AssistantIcon::new(("row-light", number), px(14.)).working(true).into_any_element(), "Working".into())
            }
            ConversationState::Waiting if chat.asks.is_some() => (icon, time()),
            ConversationState::Waiting => (icon, "Waiting for your reply".into()),
            ConversationState::Failed => (icon, "Stopped with an error".into()),
            ConversationState::Idle => (icon, time()),
        };
        // What it asks can be read here, and is answered in the chat.
        let below = match chat.state {
            ConversationState::Waiting => chat.asks.as_ref().or(chat.problem.as_ref()),
            ConversationState::Failed => chat.problem.as_ref(),
            ConversationState::Working | ConversationState::Idle => None,
        };
        let has_failed = chat.state == ConversationState::Failed;
        let below = below.map(|words| {
            let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
            let color = if has_failed { c.waiting_text } else { c.text_secondary };
            div().truncate().text_caption(&style).text_color(color).child(words)
        });
        div()
            .id(("chat-row", number))
            .role(Role::Button)
            .aria_label(title(&chat.title))
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(high(40.))
            .px(px(12.))
            .py(px(6.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, window, cx| {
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
            .child(div().flex().flex_none().justify_center().w(px(16.)).child(front))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_body(&style)
                            .when(is_new, |this| this.font_weight(FontWeight::MEDIUM))
                            .child(title(&chat.title)),
                    )
                    .children(below),
            )
            .child(
                div()
                    .flex_none()
                    .text_caption(&style)
                    .text_color(if has_failed { c.waiting_text } else { c.text_tertiary })
                    .child(state),
            )
            .into_any_element()
    }
}

enum Deed {
    Begin,
    Rename,
    /// Lets other people at home see it, or no longer.
    Share,
    Open(PathBuf),
    Archive(bool),
    Delete,
}

/// What is asked about a new project.
struct NewProjectForm {
    name: Entity<InputState>,
    icon: Entity<IconChoice>,
    about: Entity<TextareaState>,
    audience: Audience,
    /// Where the folder is, once it has one.
    computer: Uuid,
    folder: Folder,
    /// The chat that it is made for.
    chat: Option<Uuid>,
    assistant: Entity<Assistant>,
    /// Where people go on once it is there.
    page: (WeakEntity<Page>, AnyWindowHandle),
    is_busy: bool,
    trouble: Option<SharedString>,
}

impl NewProjectForm {
    fn new(
        name: SharedString,
        folder: Folder,
        chat: Option<Uuid>,
        assistant: Entity<Assistant>,
        page: (WeakEntity<Page>, AnyWindowHandle),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let icon = cx.new(|cx| {
            let mut icon = IconChoice::new(None, window, cx).takes_guess();
            icon.set_name(&name, &[], cx);
            icon
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Add name").default_value(name));
        cx.subscribe_in(&name, window, |this, name, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                let name = name.read(cx).value();
                this.icon.update(cx, |icon, cx| icon.set_name(&name, &[], cx));
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.make(cx),
            _ => {}
        })
        .detach();
        let about = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("For example: We travel with two kids and don't eat fish.")
        });
        cx.subscribe(&assistant, |this, _, Trouble(words), cx| {
            if this.is_busy {
                (this.is_busy, this.trouble) = (false, Some(words.clone()));
                cx.notify();
            }
        })
        .detach();
        // A computer can be turned on meanwhile.
        cx.observe(&assistant, |_, _, cx| cx.notify()).detach();
        let computer = match folder {
            Folder::New(computer) | Folder::Existing(computer, _) => computer,
            Folder::None => hands::first(cx),
        };
        Self {
            name,
            icon,
            about,
            audience: Audience::OF_NEW,
            computer,
            folder,
            chat,
            assistant,
            page,
            is_busy: false,
            trouble: None,
        }
    }

    fn make(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || self.is_busy {
            return;
        }
        (self.is_busy, self.trouble) = (true, None);
        let ready = match &self.folder {
            Folder::None => None,
            Folder::New(computer) => Some(hands::new_folder(*computer, &name, cx)),
            Folder::Existing(computer, folder) => Some(hands::choose(*computer, folder.clone(), cx)),
        };
        cx.spawn(async move |this, cx| {
            let computer = match ready {
                Some(ready) => ready.await.map(Some),
                None => Ok(None),
            };
            this.update(cx, |this, cx| match computer {
                Ok(computer) => this.make_in(name, computer, cx),
                Err(why) => {
                    (this.is_busy, this.trouble) = (false, Some(why));
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }

    fn make_in(&mut self, name: String, computer: Option<Computer>, cx: &mut Context<Self>) {
        let new = NewProject {
            name,
            icon: self.icon.read(cx).icon().unwrap_or_default(),
            about: self.about.read(cx).value().trim().to_owned(),
            audience: self.audience,
            computer,
        };
        let made = self.assistant.update(cx, |assistant, cx| assistant.make_project(new, cx));
        let ((page, there), chat) = (self.page.clone(), self.chat);
        cx.spawn(async move |this, cx| {
            // What went wrong is said by the assistant.
            let Some(project) = made.await else { return };
            let _ = this.update(cx, |_, cx| {
                cx.defer(hub_ui::close_dialogs);
                let _ = there.update(cx, |_, window, cx| {
                    window.activate_window();
                    page.update(cx, |page, cx| page.go_on_in(project.id, chat, window, cx))
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let computer = self.computer;
        let chosen = hands::pick_folder(computer, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(folder) = chosen.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                // Whoever has not named it yet means what is in there.
                if this.name.read(cx).value().trim().is_empty() {
                    let name = hands::name(&folder);
                    this.icon.update(cx, |icon, cx| icon.set_name(&name, &[], cx));
                    this.name.update(cx, |field, cx| field.set_value(name, window, cx));
                }
                (this.computer, this.folder) = (computer, Folder::Existing(computer, folder));
                cx.notify();
            });
        })
        .detach();
    }

    /// Another computer has other folders.
    fn choose_computer(&mut self, computer: Uuid, cx: &mut Context<Self>) {
        if computer != self.computer {
            (self.computer, self.folder) = (computer, Folder::New(computer));
            cx.notify();
        }
    }

    fn who(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let choice = visible_to("who", self.audience, cx, move |audience, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.audience = audience;
                cx.notify();
            });
        });
        let means = form_words(seen_by_means(self.audience, cx), cx);
        let note = (self.audience != Audience::Private).then(|| form_words(SHARED, cx));
        div().w_full().child(choice).child(means).child(smooth("who-note").children(note))
    }

    fn where_it_is(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let selected = match self.folder {
            Folder::None => 0,
            Folder::New(_) => 1,
            Folder::Existing(..) => 2,
        };
        let names = &["None", "New folder", "Existing folder"];
        let choice = Segmented::new("folder", names, selected, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| {
                match index {
                    0 => this.folder = Folder::None,
                    1 => this.folder = Folder::New(this.computer),
                    _ => this.choose_folder(window, cx),
                }
                cx.notify();
            });
        });
        let note: SharedString = match &self.folder {
            Folder::None => "For websites, programs and documents that the assistant creates or edits with you.".into(),
            Folder::New(_) => "Created in Documents, under Projects.".into(),
            Folder::Existing(_, folder) => folder.clone().into(),
        };
        let computer = (self.folder != Folder::None).then(|| self.which_computer(cx));
        let computer = computer.map(|computer| form_row("Computer", computer, cx));
        div()
            .w_full()
            .child(Labeled::new("Folder", choice))
            .child(form_words(note, cx))
            .child(smooth("folder-computer").children(computer))
    }

    /// The computer that the folder is on, with a menu of all others.
    fn which_computer(&self, cx: &mut Context<Self>) -> AnyElement {
        let (ready, others) = hands::computers(cx);
        let now = ready.iter().find(|(id, _)| *id == self.computer).map(|(_, name)| name.clone());
        let options = ready.iter().enumerate().map(|(at, (id, name))| {
            let one = Picked::from(name.clone()).chosen(*id == self.computer);
            if at == 0 { one.heading("Computer") } else { one }
        });
        let options = options.chain([hands::other_computers(&others)]).collect();
        let this = cx.weak_entity();
        let trigger = Button::new("computer", now.unwrap_or_else(|| hands::OFF.into())).icon(Icon::Laptop).opens_menu();
        menu("computers", trigger, Anchor::TopLeft, options, move |index, _, cx| match ready.get(index) {
            Some((id, _)) => drop(this.update(cx, |this, cx| this.choose_computer(*id, cx))),
            None => cx.defer(|cx| {
                hub_ui::close_dialogs(cx);
                hands::show_computers(cx);
            }),
        })
        .into_any_element()
    }
}

impl Render for NewProjectForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.name.read(cx).value().trim().is_empty();
        let trouble =
            self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't create the project").text(words));
        // In a browser there may be no computer that can be used right now.
        let has_computer = self.folder != Folder::None || !hands::computers(cx).0.is_empty();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(form_name(self.icon.clone(), Field::new(&self.name, "Name")))
                    .child(LongField::new(&self.about, "Instructions (optional)")),
            )
            .child(FormGroup::new().child(self.who(cx)).children(has_computer.then(|| self.where_it_is(cx))));
        let content = dialog_content(content, window, cx);
        let create = Button::new("create", "Create")
            .primary()
            .busy(self.is_busy)
            .needs(is_empty.then_some("Enter a name"))
            .on_click(cx.listener(|this, _, _, cx| this.make(cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(content)
            .child(smooth("trouble").in_gap(px(14.)).children(trouble))
            .child(dialog_buttons(create, cancel, None, cx))
    }
}

/// Whether there is a folder at this path. One can be moved or deleted while the hub still knows it.
pub(crate) fn is_there(folder: &str) -> bool {
    Path::new(folder).is_dir()
}
