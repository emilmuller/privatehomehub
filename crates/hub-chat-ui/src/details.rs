//! What belongs to a project besides its chats: instructions for the assistant, files and other things of the hub, and a
//! folder on one of the person's computers.

use std::path::PathBuf;

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, ExternalPaths, Focusable, MouseButton, MouseDownEvent, Pixels,
    Point, SharedString, WeakEntity, Window, div, px,
};
use hub_app::{Account, DraggedFiles, Loaded, ask_files, failure, online, show, thing};
use hub_client::{
    Error,
    protocol::{
        Audience,
        ai::{AiEvent, Computer},
        projects::{self, Project, ProjectChange, ProjectThing},
    },
};
use hub_files_ui::{choose_photos, open_by_id, upload_into};
use hub_ui::{
    ActiveStyle, Asked, Button, FileIcon, Icon, IconChoice, IconChosen, LongField, Nearby, Picked, StyledText,
    close_dialog, dialog_buttons, high, in_order, open_dialog, open_menu, progress_ring, smooth,
};
use uuid::Uuid;

use crate::{
    assistant::Assistant,
    hands::{self, Where, places_to_work},
    page::Page,
    project::is_there,
};

/// So many files are listed until somebody wants to see all.
const AT_FIRST: usize = 8;

pub(crate) struct Details {
    pub project: Uuid,
    assistant: Entity<Assistant>,
    page: WeakEntity<Page>,
    pub icon: Entity<IconChoice>,
    things: Loaded<Vec<ProjectThing>>,
    shows_all: bool,
    /// How many files are being uploaded.
    uploading: usize,
    trouble: Option<SharedString>,
    /// In a narrow window it takes turns with the chats.
    pub is_in_front: bool,
    pub shows_all_chats: bool,
}

impl Details {
    pub fn new(
        project: &Project,
        assistant: Entity<Assistant>,
        page: WeakEntity<Page>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = project.id;
        let icon = cx.new(|cx| {
            let mut icon =
                IconChoice::new(Some(&project.icon).filter(|icon| !icon.is_empty()).map(String::as_str), window, cx);
            icon.set_name(&project.name, &[], cx);
            icon
        });
        cx.subscribe(&icon, move |this, icon, _: &IconChosen, cx| {
            let icon = icon.read(cx).icon().unwrap_or_default();
            this.change(ProjectChange { icon: Some(icon), ..Default::default() }, cx);
        })
        .detach();
        Loaded::follow(
            cx,
            projects::TOPICS,
            |this: &mut Self| &mut this.things,
            move |session| async move { session.ai().project_things(id).await },
        );
        cx.subscribe(&assistant, |this, _, event: &AiEvent, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::ProjectsChanged) {
                this.load(cx);
            }
        })
        .detach();
        cx.observe_in(&assistant, window, |this, _, window, cx| this.follow_icon(window, cx)).detach();
        Self {
            project: id,
            assistant,
            page,
            icon,
            things: Loaded::Loading,
            shows_all: false,
            uploading: 0,
            trouble: None,
            is_in_front: false,
            shows_all_chats: false,
        }
    }

    fn load(&self, cx: &mut Context<Self>) {
        let (ai, id) = (Account::session(cx).ai(), self.project);
        Loaded::fetch(cx, |this: &mut Self| &mut this.things, async move { ai.project_things(id).await });
    }

    /// Somebody else at home, or the assistant, has given the project another icon or name.
    fn follow_icon(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(project) = self.assistant.read(cx).project(self.project).cloned() else { return };
        self.icon.update(cx, |icon, cx| {
            icon.set_name(&project.name, &[], cx);
            icon.set_icon(&project.icon, cx);
        });
    }

    fn change(&self, change: ProjectChange, cx: &mut Context<Self>) {
        let id = self.project;
        self.assistant.update(cx, |assistant, cx| assistant.change_project(id, change, cx));
    }

    // Files

    /// Uploads files from this computer and puts them into the project.
    fn upload(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(project) = self.assistant.read(cx).project(self.project).cloned() else { return };
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.uploading += count;
        self.trouble = None;
        cx.notify();
        // A folder cannot have these in its name.
        let name = project.name.replace(['/', '\\'], " ");
        let arrived = upload_into(vec!["Projects".into(), name], project.audience, paths, cx);
        let ai = Account::session(cx).ai();
        let added = cx.spawn(async move |_, cx| {
            let things = arrived.await?;
            cx.update(|cx| online(cx, async move { ai.add_to_project(project.id, things).await })).await.map(drop)
        });
        cx.spawn(async move |this, cx| {
            let added = added.await;
            this.update(cx, |this, cx| {
                this.uploading -= count;
                this.has_changed(added, cx);
            })
        })
        .detach();
    }

    /// Puts something into the project that is on the hub already.
    fn add(&mut self, things: Vec<Uuid>, cx: &mut Context<Self>) {
        if things.is_empty() {
            return;
        }
        let (ai, id) = (Account::session(cx).ai(), self.project);
        let answer = online(cx, async move { ai.add_to_project(id, things).await.map(drop) });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.has_changed(answer, cx))
        })
        .detach();
    }

    fn take_out(&mut self, thing: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(things) = &mut self.things {
            things.retain(|other| other.id != thing);
        }
        cx.notify();
        let (ai, id) = (Account::session(cx).ai(), self.project);
        let answer = online(cx, async move { ai.take_out_of_project(id, thing).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.has_changed(answer, cx))
        })
        .detach();
    }

    fn has_changed(&mut self, answer: Result<(), Error>, cx: &mut Context<Self>) {
        self.trouble = answer.err().map(|error| failure(&error, cx));
        self.load(cx);
        cx.notify();
    }

    fn add_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let options =
            vec![Picked::from("Upload files").icon(Icon::File), Picked::from("Add photos").icon(Icon::Photos)];
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let there = this.clone();
            if index == 1 {
                let done = move |photos: Vec<hub_client::protocol::WallPhoto>, cx: &mut App| {
                    let photos = photos.iter().map(|photo| photo.id).collect();
                    let _ = there.update(cx, |this, cx| this.add(photos, cx));
                };
                return choose_photos("Add photos", Vec::new(), done, window, cx);
            }
            let chosen = ask_files("Upload files", None, window);
            cx.spawn(async move |cx| {
                let chosen = chosen.await;
                let _ = there.update(cx, |this, cx| this.upload(chosen, cx));
            })
            .detach();
        };
        open_menu(at, options, on_pick, window, cx);
    }

    // Drawing

    /// A part with a title and what people can do about it.
    fn part(name: impl Into<SharedString>, tool: Option<Button>, cx: &App) -> Div {
        let style = cx.style();
        let c = &style.colors;
        div().flex().flex_col().rounded(style.metrics.card_radius).bg(c.card).child(
            div()
                .flex()
                .items_center()
                .h(high(40.))
                .pl(px(14.))
                .pr(px(6.))
                .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(name.into()))
                .children(tool),
        )
    }

    fn quiet(words: impl Into<SharedString>, cx: &App) -> Div {
        let style = cx.style();
        div().px(px(14.)).pb(px(12.)).text_caption(&style).text_color(style.colors.text_tertiary).child(words.into())
    }

    fn instructions(&self, project: &Project, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let edit = cx.listener(|this, _: &ClickEvent, window, cx| this.edit_instructions(window, cx));
        let about = project.about.trim().to_owned();
        let (icon, name) = if about.is_empty() { (Icon::Add, "Add") } else { (Icon::Edit, "Edit") };
        let tool = Button::icon_only("edit-instructions", icon, name).small().on_click(edit);
        let part = Self::part("Instructions", Some(tool), cx);
        if about.is_empty() {
            return part.child(Self::quiet("What the assistant should know and do in every chat of this project.", cx));
        }
        let open = cx.listener(|this, _: &ClickEvent, window, cx| this.edit_instructions(window, cx));
        part.child(
            div()
                .id("instructions")
                .mx(px(6.))
                .mb(px(6.))
                .px(px(8.))
                .py(px(6.))
                .mt(px(-6.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(style.colors.subtle_hover))
                .text_note(&style)
                .line_clamp(7)
                .on_click(open)
                .child(about),
        )
    }

    fn edit_instructions(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.assistant.read(cx).project(self.project).cloned() else { return };
        let this = cx.weak_entity();
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| Instructions {
                text: cx.new(|cx| TextareaState::new(window, cx).default_value(project.about)),
                audience: project.audience,
                details: this,
            });
            let focus = form.read(cx).text.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog("Instructions", px(600.), make, window, cx);
    }

    fn files(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let add = Button::icon_only("add-files", Icon::Add, "Add files")
            .small()
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.add_menu(event.position(), window, cx)));
        let empty = Vec::new();
        let things = self.things.ready().unwrap_or(&empty);
        let files: Vec<_> = things.iter().filter(|thing| is_file(thing)).collect();
        let most = if self.shows_all { files.len() } else { AT_FIRST };
        let rows: Vec<_> = files.iter().take(most).map(|thing| (thing.id, self.thing(thing, cx))).collect();
        let more = (files.len() > most).then(|| {
            Button::new("all-files", format!("Show all {}", files.len())).small().on_click(cx.listener(
                |this, _, _, cx| {
                    this.shows_all = true;
                    cx.notify();
                },
            ))
        });
        let uploading = (self.uploading > 0).then(|| {
            let words = match self.uploading {
                1 => "Uploading 1 file…".to_owned(),
                count => format!("Uploading {count} files…"),
            };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .pb(px(10.))
                .text_caption(&style)
                .child(progress_ring("uploading", px(14.), cx))
                .child(words)
        });
        let is_empty = files.is_empty() && self.uploading == 0 && self.things.ready().is_some();
        let nothing = is_empty.then(|| Self::quiet("Files and photos that the assistant can use. Drop them here.", cx));
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().px(px(14.)).pb(px(12.)).text_caption(&style).text_color(c.critical).child(words));
        Self::part("Files", Some(add), cx)
            .children(nothing)
            .child(div().px(px(6.)).when(!rows.is_empty(), |this| this.pb(px(8.))).child(in_order(
                "files",
                px(0.),
                rows,
            )))
            .children(more.map(|more| div().flex().px(px(12.)).pb(px(10.)).child(more)))
            .child(smooth("uploading").children(uploading))
            .child(smooth("files-trouble").children(trouble))
    }

    /// Events, people and whatever else the assistant put here.
    fn related(&self, cx: &mut Context<Self>) -> Option<Div> {
        let others: Vec<_> = self.things.ready()?.iter().filter(|thing| !is_file(thing)).collect();
        if others.is_empty() {
            return None;
        }
        let rows: Vec<_> = others.iter().map(|thing| (thing.id, self.thing(thing, cx))).collect();
        Some(Self::part("Related", None, cx).child(div().px(px(6.)).pb(px(8.)).child(in_order(
            "related",
            px(0.),
            rows,
        ))))
    }

    fn thing(&self, about: &ProjectThing, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = about.id;
        let number = id.as_u64_pair().1;
        let group = SharedString::from(format!("thing-{id}"));
        let front = match about.kind.as_str() {
            "file" => FileIcon::of(&about.name).into_any_element(),
            "folder" => FileIcon::folder().into_any_element(),
            kind => icon_of(kind).size(px(16.)).text_color(c.text_secondary).into_any_element(),
        };
        let away = Button::icon_only(("take-out", number), Icon::Close, "Remove from project").small().on_click(
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.take_out(id, cx);
            }),
        );
        let opens = can_open(&about.kind);
        let (kind, menu_kind) = (about.kind.clone(), about.kind.clone());
        div()
            .id(("thing", number))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(32.))
            .px(px(8.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .when(opens, |this| this.on_click(move |_, _, cx| open(&kind, id, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.thing_menu(id, &menu_kind, event.position, window, cx);
                }),
            )
            .child(div().flex_none().child(front))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(about.name.clone()))
            .child(div().mr(px(-5.)).child(Nearby::new(("tools", number), group).child(away)))
            .into_any_element()
    }

    fn thing_menu(&self, id: Uuid, kind: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let opens = can_open(kind);
        let mut options = vec![Picked::from("Remove from project").icon(Icon::Close)];
        if opens {
            options.insert(0, Picked::from("Open").icon(Icon::Apart));
        }
        let (this, kind) = (cx.weak_entity(), kind.to_owned());
        let on_pick = move |index: usize, _: &mut Window, cx: &mut App| {
            if opens && index == 0 {
                return open(&kind, id, cx);
            }
            let _ = this.update(cx, |this, cx| this.take_out(id, cx));
        };
        open_menu(at, options, on_pick, window, cx);
    }

    /// Where the assistant works, one folder for each computer that it uses.
    fn folders(&self, project: &Project, cx: &mut Context<Self>) -> Div {
        let places: Vec<_> = project.computer.iter().chain(&project.also_on).cloned().collect();
        let there: Vec<_> = places.iter().map(|place| place.device_id).collect();
        let has_more = hands::computers(cx).0.iter().any(|(id, _)| !there.contains(id));
        let name = if places.is_empty() { "Choose a folder" } else { "Add a folder on another computer" };
        let add = has_more.then(|| {
            Button::icon_only("add-folder", Icon::Add, name).small().on_click(cx.listener(
                move |this, event: &ClickEvent, window, cx| {
                    let options = places_to_work(&there, cx).into_iter();
                    let is_first = there.is_empty();
                    let deed = |place| if is_first { Deed::Work(place) } else { Deed::AlsoWork(place) };
                    let options = options.map(|(option, place)| (option, deed(place))).collect();
                    this.folder_menu(event.position(), options, window, cx);
                },
            ))
        });
        let part = Self::part(if places.len() > 1 { "Folders" } else { "Folder" }, add, cx);
        if places.is_empty() {
            return part
                .child(Self::quiet("Where the assistant can create and edit files with you, such as a website.", cx));
        }
        part.children(places.iter().enumerate().map(|(at, place)| self.folder(at, place, cx)))
    }

    fn folder(&self, at: usize, computer: &Computer, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_here = hands::is_here(computer, cx);
        let more = {
            let computer = computer.clone();
            Button::icon_only(("folder-menu", at), Icon::More, "More").small().on_click(cx.listener(
                move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let options = Self::deeds(at == 0, &computer, cx);
                    this.folder_menu(event.position(), options, window, cx);
                },
            ))
        };
        let place = hands::name_of(computer, cx);
        let is_missing = is_here && !is_there(&computer.folder);
        let note: SharedString = match is_missing {
            true => "This folder was moved or deleted.".into(),
            false if !hands::is_on(computer.device_id, cx) => format!("{place}: {}", hands::OFF).into(),
            false => format!("{place}: {}", computer.folder).into(),
        };
        let folder = PathBuf::from(&computer.folder);
        div()
            .id(("folder", at))
            .flex()
            .items_center()
            .gap(px(10.))
            .mx(px(6.))
            .mb(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded(style.metrics.control_radius)
            .when(is_here && !is_missing, |this| {
                this.hover(|this| this.bg(c.subtle_hover)).on_click(move |_, _, cx| cx.open_with_system(&folder))
            })
            .child(div().flex_none().child(FileIcon::folder().size(px(20.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_body(&style).child(hands::name(&computer.folder)))
                    .child(
                        // Where it begins and how it ends say most.
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_caption(&style)
                            .text_color(if is_missing { c.critical } else { c.text_tertiary })
                            .child(note),
                    ),
            )
            .child(div().flex_none().child(more))
    }

    /// What somebody can do with one of the folders.
    fn deeds(is_main: bool, computer: &Computer, cx: &App) -> Vec<(Picked, Deed)> {
        let mut deeds = Vec::new();
        if hands::is_here(computer, cx) {
            let show = Picked::from("Show in folder").icon(Icon::Folder);
            deeds.push((show, Deed::Show(PathBuf::from(&computer.folder))));
        }
        if hands::is_on(computer.device_id, cx) {
            let place = Where::Existing(computer.device_id);
            let deed = if is_main { Deed::Work(place) } else { Deed::AlsoWork(place) };
            deeds.push((Picked::from("Choose another folder").icon(Icon::Folder), deed));
        }
        // Without a folder in it, the work there ends.
        let none = Some(Computer { folder: String::new(), ..computer.clone() });
        let change = match is_main {
            true => ProjectChange { computer: none, ..Default::default() },
            false => ProjectChange { also_on: none, ..Default::default() },
        };
        let remove = Picked::from("Remove").icon(Icon::Close).note("Keeps the folder and its files");
        deeds.push((if deeds.is_empty() { remove } else { remove.divided() }, Deed::Change(Box::new(change))));
        deeds
    }

    fn folder_menu(&self, at: Point<Pixels>, deeds: Vec<(Picked, Deed)>, window: &mut Window, cx: &mut Context<Self>) {
        let (options, deeds): (Vec<_>, Vec<_>) = deeds.into_iter().unzip();
        let this = cx.weak_entity();
        let on_pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match &deeds[index] {
                Deed::Show(folder) => cx.open_with_system(folder),
                Deed::Work(place) => {
                    let _ = this.page.update(cx, |page, cx| page.work_in(place.clone(), window, cx));
                }
                Deed::AlsoWork(place) => {
                    let _ = this.page.update(cx, |page, cx| page.also_work_in(place.clone(), window, cx));
                }
                Deed::Change(change) => this.change(change.as_ref().clone(), cx),
            });
        };
        open_menu(at, options, on_pick, window, cx);
    }
}

enum Deed {
    Show(PathBuf),
    Work(Where),
    AlsoWork(Where),
    Change(Box<ProjectChange>),
}

fn is_file(thing: &ProjectThing) -> bool {
    matches!(thing.kind.as_str(), "file" | "folder" | "photo" | "video" | "album" | "picture")
}

fn icon_of(kind: &str) -> Icon {
    match kind {
        "photo" | "picture" | "album" => Icon::Photos,
        "video" => Icon::Video,
        "event" => Icon::Calendar,
        "person" => Icon::Person,
        "mail" => Icon::Named("mail"),
        "conversation" | "message" => Icon::Comment,
        "post" => Icon::Named("posts"),
        "note" => Icon::Named("pin"),
        _ => Icon::File,
    }
}

fn can_open(kind: &str) -> bool {
    matches!(kind, "file" | "folder" | "photo" | "video" | "picture" | "person")
}

fn open(kind: &str, id: Uuid, cx: &mut App) {
    if kind != "person" {
        return open_by_id(id, cx);
    }
    if let Some(person) = thing(&format!("people:{id}"), cx) {
        show(person, cx);
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(project) = self.assistant.read(cx).project(self.project).cloned() else { return div() };
        let dropped = cx.style().colors.selected;
        let parts = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.instructions(&project, cx))
            .child(self.files(cx))
            .children(self.related(cx))
            .child(self.folders(&project, cx));
        div()
            .rounded(cx.style().metrics.card_radius)
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(dropped))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                cx.stop_propagation();
                this.upload(paths.paths().to_vec(), cx);
            }))
            .on_drop(cx.listener(|this, files: &DraggedFiles, _, cx| {
                cx.stop_propagation();
                this.add(files.ids.to_vec(), cx);
            }))
            .child(parts)
    }
}

/// The dialog where people write what the assistant has to know in a project.
struct Instructions {
    text: Entity<TextareaState>,
    audience: Audience,
    details: WeakEntity<Details>,
}

impl Instructions {
    fn save(&self, window: &mut Window, cx: &mut Context<Self>) {
        let about = self.text.read(cx).value().trim().to_owned();
        let _ = self
            .details
            .update(cx, |details, cx| details.change(ProjectChange { about: Some(about), ..Default::default() }, cx));
        close_dialog(window, cx);
    }
}

impl Render for Instructions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let shared = if self.audience == Audience::Private { "" } else { " Everyone in the project can change it." };
        let note = format!("The assistant reads this in every chat of the project.{shared}");
        let save =
            Button::new("save", "Save").primary().on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_caption(&style).child(note))
            .child(LongField::new(&self.text, "").height(px(260.)))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
