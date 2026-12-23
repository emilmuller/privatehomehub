//! The files of the family and one's own: folders to click through, drag things into, and share.

use std::{ops::Range, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnimationExt, AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Role, SharedString, SpringAnimation, SpringConfig, Task,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use hub_app::{Account, Hit, Loaded, Section, failure, go_to, go_to_and, keep_in, on_change, online, open, words};
use hub_client::{
    Error, Session,
    protocol::{ChangeFile, Destination, File, FileKind, NewFolder, Space, WallPhoto},
};
use hub_ui::{
    ActiveStyle, Button, Edge, Field, Icon, Kind, Notice, Picked, StyledText, Tone, Toolbar, close_dialog,
    dialog_buttons, menu, open_dialog, open_menu, page_width, progress_ring, screen, side, side_item, side_title,
    side_width, status_bar,
};
use uuid::Uuid;

use crate::{
    art,
    chosen::{Chosen, bar, choose_button, each},
    cover::{follow, photo},
    motion::Rise,
    pick::{self, NameForm, Wanted},
    pictures::{Pictures, open_file},
    uploads::{Target, Uploads, drop_zone},
    viewer::{Viewer, ViewerEvent},
};

pub const FILES: Section = Section::new("files", "Files", Icon::Folder, |window, cx| {
    let page = keep_in(window, cx, FilesPage::new);
    window.focus(&page.read(cx).focus.clone(), cx);
    page.into()
})
.finds(find_everywhere);

const EDGE: f32 = 16.;
const GAP: f32 = 8.;
/// A card is at least this wide.
const CARD: f32 = 140.;
const CARD_HEIGHT: f32 = 156.;
const PICTURE: f32 = 100.;
const LINE: f32 = 30.;
/// The columns of the list after the name: when it came, and how large it is.
const COLUMNS: [f32; 2] = [150., 90.];
const LIFT: SpringConfig = SpringConfig::new(420., 34., 1.);

#[derive(Clone, PartialEq)]
enum Showing {
    /// A folder and those it is in, from the outside in. The top if there are none.
    Folder(Space, Vec<(Uuid, SharedString)>),
    Found(String),
    Trash,
}

impl Showing {
    fn target(&self) -> Option<Target> {
        match self {
            Self::Folder(space, path) => Some(Target { space: *space, folder: path.last().map(|folder| folder.0) }),
            _ => None,
        }
    }
}

/// What stands on the page.
struct Shown {
    files: Vec<File>,
    /// All photos of this space, at the top.
    photos: Option<Photos>,
}

struct Photos {
    count: usize,
    newest: Vec<WallPhoto>,
}

/// What somebody drags.
#[derive(Clone)]
struct Dragged(Arc<[File]>);

struct FilesPage {
    showing: Showing,
    shown: Loaded<Arc<Shown>>,
    loading: bool,
    outdated: bool,
    arrived: Rise,
    waiting: Rise,
    /// Lines with everything there is to know, instead of pictures.
    as_list: bool,
    /// How many are next to each other, for the arrow keys.
    columns: usize,
    chosen: Chosen,
    /// On its way to be opened by another program.
    opening: Option<Uuid>,
    viewer: Option<Entity<Viewer>>,
    search: Entity<InputState>,
    searching: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    pictures: Entity<Pictures>,
    uploads: Entity<Uploads>,
    trouble: Option<SharedString>,
    focus: FocusHandle,
}

impl FilesPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search your files"));
        cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.search_soon(cx),
            InputEvent::PressEnter { .. } => window.focus(&this.focus, cx),
            _ => {}
        })
        .detach();
        let uploads = Uploads::of(cx);
        cx.observe(&uploads, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            showing: Showing::Folder(Space::Household, Vec::new()),
            shown: Loaded::Loading,
            loading: false,
            outdated: false,
            arrived: Rise::now(260),
            waiting: Rise::now(1200),
            as_list: false,
            columns: 1,
            chosen: Chosen::default(),
            opening: None,
            viewer: None,
            search,
            searching: None,
            scroll: UniformListScrollHandle::new(),
            pictures: follow(cx),
            uploads,
            trouble: None,
            focus,
        };
        this.load(cx);
        on_change(cx, &["files"], |this, cx| this.load(cx));
        this
    }

    /// Fetches what is shown again, one round after the other.
    fn load(&mut self, cx: &mut Context<Self>) {
        const PAUSE: Duration = Duration::from_millis(250);
        self.outdated = true;
        if self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            while this.update(cx, |this, _| std::mem::take(&mut this.outdated)).unwrap_or(false) {
                let Ok((showing, answer)) = this.update(cx, |this, cx| {
                    let session = Account::session(cx);
                    (this.showing.clone(), online(cx, fetch(session, this.showing.clone())))
                }) else {
                    return;
                };
                let answer = answer.await;
                let current = this.update(cx, |this, cx| {
                    // Somebody may have gone somewhere else by now.
                    if this.showing != showing {
                        return false;
                    }
                    match answer {
                        Ok(shown) => {
                            this.chosen.keep(shown.files.iter().map(|file| file.id));
                            this.shown = Loaded::Ready(Arc::new(shown));
                        }
                        Err(error) => {
                            let words = failure(&error, cx);
                            match this.shown {
                                Loaded::Ready(_) => this.trouble = Some(words),
                                _ => this.shown = Loaded::Failed(words),
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if current.unwrap_or(false) {
                    cx.background_executor().timer(PAUSE).await;
                }
            }
            let _ = this.update(cx, |this, _| this.loading = false);
        })
        .detach();
    }

    fn go(&mut self, to: Showing, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(to, Showing::Found(_)) && !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
        }
        self.show(to, cx);
        window.focus(&self.focus, cx);
    }

    fn show(&mut self, to: Showing, cx: &mut Context<Self>) {
        self.showing = to;
        self.shown = Loaded::Loading;
        self.trouble = None;
        self.chosen.clear();
        self.arrived = Rise::now(260);
        self.waiting = Rise::now(1200);
        self.scroll = UniformListScrollHandle::new();
        self.load(cx);
        cx.notify();
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = match self.showing.clone() {
            Showing::Folder(space, mut path) if !path.is_empty() => {
                path.pop();
                Showing::Folder(space, path)
            }
            Showing::Found(_) => Showing::Folder(Space::Household, Vec::new()),
            _ => return,
        };
        self.go(to, window, cx);
    }

    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _ = this.update(cx, |this, cx| {
                let text = this.search.read(cx).value().trim().to_owned();
                let searching = matches!(this.showing, Showing::Found(_));
                if !text.is_empty() {
                    this.showing = Showing::Found(text);
                    // What was found before stays until there is something new.
                    if !searching {
                        this.waiting = Rise::now(1200);
                        this.shown = Loaded::Loading;
                    }
                    this.load(cx);
                    cx.notify();
                } else if searching {
                    this.show(Showing::Folder(Space::Household, Vec::new()), cx);
                }
            });
        }));
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer.is_some() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" if !self.chosen.is_empty() => self.chosen.clear(),
            "escape" => self.up(window, cx),
            "a" if event.keystroke.modifiers.secondary(cx) && self.focus.is_focused(window) => {
                self.chosen.choose_all(self.shown.ready().iter().flat_map(|shown| shown.files.iter().map(|it| it.id)));
            }
            "delete" if !self.chosen.is_empty() && self.focus.is_focused(window) => {
                let deed = if self.showing == Showing::Trash { Deed::Erase } else { Deed::Trash };
                self.act(deed, &self.all_chosen(), window, cx);
            }
            "backspace" if self.focus.is_focused(window) => self.up(window, cx),
            "enter" if self.focus.is_focused(window) => {
                if let [file] = self.all_chosen().as_slice() {
                    self.click(file, window, cx);
                }
            }
            "f2" => {
                if let [file] = self.all_chosen().as_slice() {
                    self.rename(file, window, cx);
                }
            }
            key @ ("left" | "right" | "up" | "down") if self.focus.is_focused(window) => {
                let by = match key {
                    "left" => -1,
                    "right" => 1,
                    "up" => -(self.columns as isize),
                    _ => self.columns as isize,
                };
                self.step(by, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn click(&mut self, file: &File, window: &mut Window, cx: &mut Context<Self>) {
        match (&self.showing, file.kind) {
            // Nothing in the trash opens. The menu says what can be done.
            (Showing::Trash, _) => {}
            (Showing::Folder(space, path), FileKind::Folder) => {
                let mut path = path.clone();
                path.push((file.id, file.name.clone().into()));
                self.go(Showing::Folder(*space, path), window, cx);
            }
            (_, FileKind::Folder) => {
                self.go(Showing::Folder(file.space, vec![(file.id, file.name.clone().into())]), window, cx);
            }
            (_, FileKind::Photo) if file.has_preview => self.look_at(file.id, window, cx),
            _ if open::is_program(&file.name) => self.save(file, cx),
            _ => self.open(file, cx),
        }
    }

    /// Chooses the one that is this far from the last one.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.ready().filter(|shown| !shown.files.is_empty()) else { return };
        let now = self.chosen.last().and_then(|last| shown.files.iter().position(|file| file.id == last));
        let next = now.map_or(0, |now| now.saturating_add_signed(by).min(shown.files.len() - 1));
        self.chosen.only(shown.files[next].id);
        let place = next + usize::from(shown.photos.is_some() && !self.as_list);
        self.scroll.scroll_to_item(place / self.columns, gpui_kit::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// One click chooses, two open, as people are used to from the files on their computer.
    fn press(&mut self, index: usize, file: &File, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = event.modifiers();
        window.focus(&self.focus, cx);
        if event.click_count() == 2 {
            self.click(file, window, cx);
        } else if keys.secondary(cx) || keys.shift {
            self.choose(index, keys.shift, cx);
        } else {
            self.chosen.only(file.id);
            cx.notify();
        }
    }

    fn look_at(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.ready() else { return };
        let photos: Vec<WallPhoto> = shown.files.iter().filter_map(as_photo).collect();
        let Some(index) = photos.iter().position(|photo| photo.id == id) else { return };
        let people = online(cx, {
            let session = Account::session(cx);
            async move { session.people().await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let people = people.await.unwrap_or_default().into_iter().map(|person| person.person).collect();
            this.update_in(cx, |this, window, cx| {
                let viewer = cx.new(|cx| Viewer::new(Arc::new(photos), index, None, people, window, cx));
                cx.subscribe_in(&viewer, window, |this, _, event, window, cx| {
                    if matches!(event, ViewerEvent::Closed) {
                        this.viewer = None;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }
                })
                .detach();
                this.viewer = Some(viewer);
                cx.notify();
            })
        })
        .detach();
    }

    fn open(&mut self, file: &File, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        self.opening = Some(file.id);
        let opened = open_file(file, cx);
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.opening = None;
                this.trouble = opened.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn save(&mut self, file: &File, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), Some(&file.name));
        let (session, id) = (Account::session(cx), file.id);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.call(cx, async move { session.download(id, &path).await });
            });
        })
        .detach();
    }

    /// Asks the hub to do something. What changes is heard from it, too.
    fn call(&mut self, cx: &mut Context<Self>, call: impl Future<Output = Result<(), Error>> + Send + 'static) {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    /// The same for several, and then nothing is chosen anymore.
    fn call_each<F>(
        &mut self,
        files: &[File],
        cx: &mut Context<Self>,
        call: impl Fn(Session, Uuid) -> F + Send + 'static,
    ) where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        self.chosen.clear();
        let session = Account::session(cx);
        self.call(cx, each(session, files.iter().map(|file| file.id).collect(), call));
    }

    fn move_to(&mut self, files: &[File], space: Space, parent: Option<Uuid>, cx: &mut Context<Self>) {
        self.call_each(files, cx, move |session, id| async move {
            let change = ChangeFile { move_to: Some(Destination { space, parent }), ..Default::default() };
            session.change_file(id, &change).await.map(drop)
        });
    }

    /// In the order they are shown in.
    fn all_chosen(&self) -> Vec<File> {
        let shown = self.shown.ready().into_iter().flat_map(|shown| &shown.files);
        shown.filter(|file| self.chosen.contains(&file.id)).cloned().collect()
    }

    /// What somebody means by pointing at a file: all that are chosen if it is one of them.
    fn meant(&self, file: &File) -> Vec<File> {
        if self.chosen.contains(&file.id) { self.all_chosen() } else { vec![file.clone()] }
    }

    fn change(&mut self, file: Uuid, change: ChangeFile, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.call(cx, async move { session.change_file(file, &change).await.map(drop) });
    }

    fn put_into(&mut self, dragged: &Dragged, space: Space, parent: Option<Uuid>, cx: &mut Context<Self>) {
        let elsewhere = |file: &&File| (file.space, file.parent) != (space, parent) && Some(file.id) != parent;
        let files: Vec<File> = dragged.0.iter().filter(elsewhere).cloned().collect();
        if !files.is_empty() {
            self.move_to(&files, space, parent, cx);
        }
    }

    fn rename(&mut self, file: &File, window: &mut Window, cx: &mut Context<Self>) {
        let (page, id) = (cx.entity().downgrade(), file.id);
        let now = file.name.clone();
        let form = move |window: &mut Window, cx: &mut Context<NameForm>| {
            NameForm::new("Name", "Rename", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let change = ChangeFile { name: Some(name), ..Default::default() };
                let _ = page.update(cx, |page, cx| page.change(id, change, cx));
            })
            .starting_with(&now, window, cx)
        };
        pick::ask_name("Another name", form, window, cx);
    }

    fn make_folder(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        let form = move |window: &mut Window, cx: &mut Context<NameForm>| {
            NameForm::new("Name", "Create", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let folder = NewFolder { space: target.space, parent: target.folder, name };
                let session = Account::session(cx);
                let _ = page.update(cx, |page, cx| {
                    page.call(cx, async move { session.create_folder(&folder).await.map(drop) });
                });
            })
        };
        pick::ask_name("New folder", form, window, cx);
    }

    fn erase(&mut self, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        let title = match files {
            [file] => format!("Delete “{}” for good?", file.name),
            files => format!("Delete {} for good?", things(files.len() as u64)),
        };
        let (page, files) = (cx.entity().downgrade(), files.to_vec());
        open_dialog(title, px(440.), |_, cx| cx.new(|_| Sure { page, files }), window, cx);
    }

    fn deeds(&self, files: &[File]) -> Vec<Deed> {
        if self.showing == Showing::Trash {
            return vec![Deed::BringBack, Deed::Erase];
        }
        let share = if files.iter().any(|file| file.space == Space::Household) { Deed::Hide } else { Deed::Share };
        let [file] = files else { return vec![share, Deed::Trash] };
        let open = match file.kind {
            FileKind::Folder => vec![Deed::Open],
            _ if open::is_program(&file.name) => vec![Deed::Save],
            FileKind::Photo => vec![Deed::Open, Deed::Apart, Deed::Save],
            _ => vec![Deed::Open, Deed::Save],
        };
        open.into_iter().chain([Deed::Rename, share, Deed::Trash]).collect()
    }

    fn act(&mut self, deed: Deed, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        match (deed, files) {
            (Deed::Open, [file]) => self.click(file, window, cx),
            (Deed::Save, [file]) => self.save(file, cx),
            (Deed::Rename, [file]) => self.rename(file, window, cx),
            (Deed::Apart, [file]) => {
                let id = file.id.to_string();
                cx.defer(move |cx| crate::viewer::reopen(&id, cx));
            }
            // These are only offered for one.
            (Deed::Open | Deed::Apart | Deed::Save | Deed::Rename, _) => {}
            (Deed::Share, _) => self.move_to(files, Space::Household, None, cx),
            (Deed::Hide, _) => self.move_to(files, Space::Private, None, cx),
            (Deed::Trash, _) => self.call_each(files, cx, |session, id| async move { session.move_to_trash(id).await }),
            (Deed::BringBack, _) => {
                self.call_each(files, cx, |session, id| async move { session.bring_back(id).await.map(drop) })
            }
            (Deed::Erase, _) => self.erase(files, window, cx),
        }
    }

    /// What can be done with everything that is chosen.
    fn actions(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.all_chosen();
        // One can do more, but not with a button for each.
        let deeds = self.deeds(&files).into_iter().filter(|deed| deed.for_many());
        let buttons: Vec<AnyElement> = deeds
            .map(|deed| {
                let (icon, text) = deed.looks();
                let files = files.clone();
                Button::new(text, text)
                    .icon(icon)
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, window, cx| this.act(deed, &files, window, cx)))
                    .into_any_element()
            })
            .collect();
        let none = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.chosen.clear();
            cx.notify();
        });
        // One that was only clicked is no reason to put something in the way.
        bar(if files.len() > 1 { files.len() } else { 0 }, |_, _| buttons, none, window, cx)
    }

    /// The places to go. Things can be dropped on them.
    fn places(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.style().colors.clone();
        let is_in = |wanted: Space| matches!(&self.showing, Showing::Folder(space, _) if *space == wanted);
        let of = |space, id, icon, name, cx: &mut Context<Self>| {
            let c = c.clone();
            side_item(id, icon, name, None, is_in(space), cx)
                .drag_over::<Dragged>(move |this, _, _, _| this.bg(c.glow).text_color(c.accent_text))
                .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| this.put_into(dragged, space, None, cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go(Showing::Folder(space, Vec::new()), window, cx);
                }))
        };
        let trash = side_item("trash-place", Icon::Delete, "Trash", None, self.showing == Showing::Trash, cx)
            .on_drop(cx.listener(|this, dragged: &Dragged, window, cx| {
                this.act(Deed::Trash, &dragged.0.clone(), window, cx);
            }))
            .on_click(cx.listener(|this, _, window, cx| this.go(Showing::Trash, window, cx)));
        let content = div().size_full().flex().flex_col().child(side_title("Files", div(), window, cx)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .px(px(8.))
                .child(of(Space::Household, "for-everyone", Icon::People, "For everyone", cx))
                .child(of(Space::Private, "only-me", Icon::Lock, "Only me", cx))
                .child(trash),
        );
        side("file-places-list", Edge::Left, 208., content, cx)
    }

    fn toolbar(&self, room: Pixels, cx: &mut Context<Self>) -> Toolbar {
        let inside = matches!(&self.showing, Showing::Folder(_, path) if !path.is_empty());
        let mut toolbar = Toolbar::new(match &self.showing {
            Showing::Trash => "Trash".into(),
            Showing::Found(text) => SharedString::from(format!("“{text}”")),
            Showing::Folder(..) => "".into(),
        });
        if inside || matches!(self.showing, Showing::Found(_)) {
            let up = Button::icon_only("up", Icon::Named("arrow-up"), "Up")
                .on_click(cx.listener(|this, _, window, cx| this.up(window, cx)));
            toolbar = toolbar.lead(div().ml(px(-8.)).occlude().child(up));
        }
        if let Some(trail) = self.trail(cx) {
            toolbar = toolbar.left(trail);
        }
        let (icon, name) = match self.as_list {
            true => (Icon::Named("layout-grid"), "Show pictures"),
            false => (Icon::Named("list"), "Show a list"),
        };
        let look = Button::icon_only("look", icon, name).on_click(cx.listener(|this, _, _, cx| {
            this.as_list = !this.as_list;
            this.scroll = UniformListScrollHandle::new();
            cx.notify();
        }));
        let width = (room - px(520.)).clamp(px(120.), px(260.));
        let search = Field::new(&self.search, "Search").bare().icon(Icon::Search);
        toolbar = toolbar.inner().right(look).right(div().w(width).px(px(4.)).child(search));
        let Some(target) = self.showing.target() else { return toolbar };
        let uploads = self.uploads.clone();
        let page = cx.entity().downgrade();
        let options = vec![
            Picked::from("New folder").icon(Icon::Folder),
            Picked::from("Files from this computer").icon(Icon::File).divided(),
            Picked::from("A folder with everything in it").icon(Icon::Upload),
        ];
        let trigger = Button::new("add", "Add").icon(Icon::Add).primary();
        let add = menu("add-menu", trigger, Anchor::TopRight, options, move |index, window, cx| match index {
            0 => {
                let _ = page.update(cx, |page, cx| page.make_folder(target, window, cx));
            }
            1 => pick::ask_for(uploads.clone(), target, Wanted::Files, cx),
            _ => pick::ask_for(uploads.clone(), target, Wanted::Folder, cx),
        });
        toolbar.right(div().pr(px(4.)).child(add))
    }

    /// How much there is, and how much of it is chosen.
    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.shown.ready().map_or(&[][..], |shown| &shown.files);
        let size =
            |files: &mut dyn Iterator<Item = &File>| words::size(files.map(|file| file.size).sum::<u64>() as i64);
        let chosen = (!self.chosen.is_empty()).then(|| {
            let bytes = size(&mut files.iter().filter(|file| self.chosen.contains(&file.id)));
            // Nobody knows how large folders are.
            match files.iter().any(|file| file.kind == FileKind::Folder && self.chosen.contains(&file.id)) {
                true => format!("{} chosen", self.chosen.len()),
                false => format!("{} chosen, {bytes}", self.chosen.len()),
            }
        });
        let words = match self.showing {
            Showing::Trash => Some("Things stay here for 30 days. Until then you can put them back."),
            _ => None,
        };
        status_bar(cx).child(things(files.len() as u64)).children(chosen).child(div().flex_1()).children(words)
    }

    /// Where we are, as a way back. Things can be dropped on every step of it.
    fn trail(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let Showing::Folder(space, path) = &self.showing else { return None };
        let space = *space;
        let first = if space == Space::Household { "For everyone" } else { "Only me" };
        let mut steps = vec![(None, SharedString::from(first))];
        steps.extend(path.iter().map(|(id, name)| (Some(*id), name.clone())));
        let last = steps.len() - 1;
        let steps = steps.into_iter().enumerate().flat_map(|(depth, (id, name))| {
            let c = style.colors.clone();
            let step = div()
                .id(("step", depth))
                .px(px(7.))
                .h(px(28.))
                .flex()
                .items_center()
                .rounded(style.metrics.control_radius)
                .text_body(&style)
                .child(name);
            let step = if depth == last {
                step.text_subtitle(&style)
            } else {
                step.role(Role::Link)
                    .cursor_pointer()
                    .text_color(c.text_secondary)
                    .hover(|this| this.bg(c.subtle_hover))
                    .drag_over::<Dragged>(move |this, _, _, _| this.bg(c.glow).text_color(c.accent_text))
                    .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| this.put_into(dragged, space, id, cx)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let path = path_of(&this.showing)[..depth].to_vec();
                        this.go(Showing::Folder(space, path), window, cx);
                    }))
            };
            let arrow = (depth < last)
                .then(|| Icon::ChevronRight.size(px(14.)).text_color(style.colors.text_tertiary).into_any_element());
            [Some(step.into_any_element()), arrow].into_iter().flatten()
        });
        let row = div().flex().items_center().gap(px(1.)).ml(px(-21.)).children(steps.collect::<Vec<_>>());
        Some(row.into_any_element())
    }

    fn card(&self, index: usize, file: &File, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let id = file.id;
        let is_folder = file.kind == FileKind::Folder;
        let hovered = window.use_keyed_state((ElementId::from(id), "hovered"), cx, |_, _| false);
        let is_hovered = *hovered.read(cx);
        let picture = as_photo(file)
            .filter(|_| file.has_preview)
            .map(|it| photo(&it, false, px(5.), 1., &self.pictures, window, cx));
        // Next to the picture, so that it takes no room from the name.
        let corner = div().absolute().top(px(2.)).right(px(2.));
        let (name, inside) = (file.name.clone(), file.inside.unwrap_or_default());
        let text = match file.kind {
            FileKind::Folder => things(inside),
            _ => format!("{}, {}", words::size(file.size as i64), words::ago(file.trashed_at.unwrap_or(file.added_at))),
        };
        let (chosen, choosing) = (self.chosen.contains(&id), self.chosen.len() > 1);
        let for_click = file.clone();
        let for_menu = file.clone();
        let for_button = file.clone();
        let trash = self.showing == Showing::Trash;
        let space = file.space;
        let glow = c.clone();

        card()
            .id(id)
            .role(Role::Button)
            .aria_label(file.name.clone())
            .map(|this| match chosen {
                true => this.bg(c.accent.opacity(0.14)).border_color(c.accent.opacity(0.45)),
                false => this.hover(|this| this.bg(c.subtle_hover)),
            })
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.press(index, &for_click, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(&for_menu, event.position, window, cx);
                }),
            )
            .when(!trash, |this| {
                this.on_drag(Dragged(self.meant(file).into()), |dragged, grabbed, _, cx| {
                    cx.new(|_| Carried { files: dragged.0.clone(), grabbed })
                })
            })
            .when(is_folder && !trash, |this| {
                this.can_drop(move |dragged, _, _| {
                    dragged.downcast_ref::<Dragged>().is_some_and(|it| it.0.iter().all(|file| file.id != id))
                })
                .drag_over::<Dragged>(move |this, _, _, _| this.bg(glow.glow).border_color(glow.accent))
                .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
                    this.put_into(dragged, space, Some(id), cx);
                }))
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(PICTURE))
                    .when(trash, |this| this.opacity(0.6))
                    .map(|this| match picture {
                        Some(picture) => this.child(picture).into_any_element(),
                        None => this
                            .with_spring(
                                (ElementId::from(id), "lift"),
                                SpringAnimation::new(LIFT).to(f32::from(is_hovered && !trash)),
                                move |this, lift| {
                                    this.child(if is_folder {
                                        art::folder(inside, lift)
                                    } else {
                                        art::paper(&name, lift)
                                    })
                                },
                            )
                            .into_any_element(),
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(CARD_HEIGHT - PICTURE - 10.))
                    .px(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_center()
                            .child(div().text_strong(&style).truncate().child(file.name.clone()))
                            .child(div().text_caption(&style).truncate().child(text)),
                    )
                    .child(if self.opening == Some(id) {
                        corner.child(progress_ring("opening", px(16.), cx)).into_any_element()
                    } else {
                        corner
                            .opacity(if is_hovered { 1. } else { 0. })
                            .child(Button::icon_only((ElementId::from(id), "more"), Icon::More, "More").on_click(
                                cx.listener(move |this, event: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_menu(&for_button, event.position(), window, cx);
                                }),
                            ))
                            .into_any_element()
                    }),
            )
            .child(choose_button(
                ElementId::from(id),
                chosen,
                choosing || is_hovered,
                (c.text_tertiary, c.flyout),
                cx.listener(move |this, event: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.choose(index, event.modifiers().shift, cx);
                }),
                cx,
            ))
            .into_any_element()
    }

    fn open_menu(&mut self, file: &File, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chosen.contains(&file.id) {
            self.chosen.only(file.id);
        }
        let files = self.all_chosen();
        let deeds = self.deeds(&files);
        let options: Vec<Picked> = deeds.iter().map(|deed| deed.picked()).collect();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.act(deeds[index], &files, window, cx));
        };
        open_menu(at, options, pick, window, cx);
        cx.notify();
    }

    /// One file as a line.
    fn line(&self, index: usize, file: &File, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let (id, space) = (file.id, file.space);
        let is_folder = file.kind == FileKind::Folder;
        let trash = self.showing == Showing::Trash;
        let chosen = self.chosen.contains(&id);
        let (for_click, for_menu, glow) = (file.clone(), file.clone(), c.clone());
        let picture = as_photo(file)
            .filter(|_| file.has_preview)
            .map(|it| div().relative().size(px(20.)).child(photo(&it, false, px(3.), 1., &self.pictures, window, cx)));
        let icon = match file.kind {
            FileKind::Folder => Icon::Folder,
            FileKind::Photo => Icon::Photos,
            FileKind::Video => Icon::Video,
            FileKind::File => Icon::File,
        };
        let size = match file.kind {
            FileKind::Folder => things(file.inside.unwrap_or_default()),
            _ => words::size(file.size as i64).to_string(),
        };
        let quiet = |words: SharedString, width: f32| {
            div().flex_none().w(px(width)).truncate().text_caption(&style).child(words)
        };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(file.name.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(LINE))
            .mx(px(EDGE - 8.))
            .px(px(8.))
            .rounded(px(4.))
            .map(|this| match chosen {
                true => this.bg(c.accent.opacity(0.14)),
                false => this.hover(|this| this.bg(c.subtle_hover)),
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.press(index, &for_click, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(&for_menu, event.position, window, cx);
                }),
            )
            .when(!trash, |this| {
                this.on_drag(Dragged(self.meant(file).into()), |dragged, grabbed, _, cx| {
                    cx.new(|_| Carried { files: dragged.0.clone(), grabbed })
                })
            })
            .when(is_folder && !trash, |this| {
                this.can_drop(move |dragged, _, _| {
                    dragged.downcast_ref::<Dragged>().is_some_and(|it| it.0.iter().all(|file| file.id != id))
                })
                .drag_over::<Dragged>(move |this, _, _, _| this.bg(glow.glow))
                .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
                    this.put_into(dragged, space, Some(id), cx);
                }))
            })
            .child(div().flex().flex_none().justify_center().w(px(20.)).map(|this| match (picture, self.opening) {
                (_, Some(opening)) if opening == id => this.child(progress_ring("opening", px(14.), cx)),
                (Some(picture), _) => this.child(picture),
                _ => {
                    let color = if is_folder { c.accent_text } else { c.text_secondary };
                    this.child(icon.size(px(16.)).text_color(color))
                }
            }))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(file.name.clone()))
            .child(quiet(words::ago(file.trashed_at.unwrap_or(file.added_at)).into(), COLUMNS[0]))
            .child(quiet(size.into(), COLUMNS[1]))
            .into_any_element()
    }

    /// What the columns of the list are.
    fn names_of_columns(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let when = if self.showing == Showing::Trash { "Deleted" } else { "Added" };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(28.))
            .px(px(EDGE))
            .border_b_1()
            .border_color(style.colors.divider)
            .text_caption(&style)
            .text_color(style.colors.text_tertiary)
            .child(div().flex_1().pl(px(30.)).child("Name"))
            .child(div().flex_none().w(px(COLUMNS[0])).child(when))
            .child(div().flex_none().w(px(COLUMNS[1])).child("Size"))
    }

    fn choose(&mut self, index: usize, range: bool, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.ready() else { return };
        self.chosen.choose(index, range, shown.files.iter().map(|file| file.id));
        cx.notify();
    }

    /// Stands for all photos, which have a place of their own.
    fn photos_card(&self, photos: &Photos, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const TILTED: [(f32, f32, f32); 3] = [(-26., 8., 0.78), (26., 8., 0.78), (0., 0., 1.)];
        let style = cx.style();
        let c = style.colors.clone();
        let prints = photos.newest.iter().rev().zip(TILTED.iter().skip(3 - photos.newest.len()));
        let prints = prints.map(|(it, (aside, down, size))| {
            let (width, height) = (76. * size, 70. * size);
            div()
                .absolute()
                .left(gpui_kit::relative(0.5))
                .ml(px(aside - width / 2.))
                .top(px(14. + down))
                .w(px(width))
                .h(px(height))
                .rounded(px(10.))
                .border_3()
                .border_color(gpui_kit::white())
                .shadow_md()
                .child(photo(it, false, px(7.), 1., &self.pictures, window, cx))
        });
        let prints: Vec<_> = prints.collect();
        card()
            .id("all-photos")
            .role(Role::Link)
            .aria_label("Photos")
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(|event, _, cx| {
                if event.click_count() == 2 {
                    go_to("photos", cx);
                }
            })
            .child(div().relative().h(px(PICTURE)).children(prints))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h(px(CARD_HEIGHT - PICTURE - 10.))
                    .text_center()
                    .child(div().text_strong(&style).child("Photos"))
                    .child(div().text_caption(&style).child(match photos.count {
                        1 => "1 photo".to_owned(),
                        count => format!("All {count} together"),
                    })),
            )
            .into_any_element()
    }

    fn rows(
        &mut self,
        rows: Range<usize>,
        columns: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(shown) = self.shown.ready().cloned() else { return Vec::new() };
        let photos = usize::from(shown.photos.is_some());
        rows.map(|row| {
            let cells = (row * columns..(row + 1) * columns).map(|n| match (n, &shown.photos) {
                (0, Some(photos)) => Some(self.photos_card(photos, window, cx)),
                _ => shown.files.get(n - photos).map(|file| self.card(n - photos, file, window, cx)),
            });
            let cells: Vec<_> =
                cells.map(|cell| div().flex_basis(px(0.)).flex_grow(1.).min_w_0().children(cell)).collect();
            div().flex().w_full().gap(px(GAP)).px(px(EDGE)).h(px(CARD_HEIGHT + GAP)).children(cells).into_any_element()
        })
        .collect()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (icon, title, text) = match &self.showing {
            Showing::Found(_) => (Icon::Search, "Nothing found", "Try another word, or a part of the name."),
            Showing::Trash => (Icon::Delete, "The trash is empty", "What you delete waits here for 30 days."),
            Showing::Folder(Space::Private, path) if path.is_empty() => {
                (Icon::Lock, "Only yours", "Nobody else at home can see what you put here, not even who runs the hub.")
            }
            Showing::Folder(..) => (Icon::Folder, "Nothing here yet", "Drop files or whole folders into this window."),
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .pt(px(110.))
            .child(icon.size(px(40.)).text_color(style.colors.text_tertiary))
            .child(div().pt(px(8.)).text_subtitle(&style).child(title))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text))
            .into_any_element()
    }

    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let shown = match &self.shown {
            Loaded::Ready(shown) => shown.clone(),
            Loaded::Failed(words) => {
                let notice = Notice::new(Tone::Critical, "Your files could not be loaded").text(words.clone());
                return div().px(px(EDGE)).child(notice).into_any_element();
            }
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                // Most of the time it is there before this can be seen.
                let shown = self.waiting.at(window, cx).powi(6);
                return div().flex().justify_center().pt(px(110.)).opacity(shown).child(ring).into_any_element();
            }
        };
        if self.as_list && !shown.files.is_empty() {
            self.columns = 1;
            let lines = cx.processor(|this: &mut Self, range: Range<usize>, window, cx| {
                let Some(shown) = this.shown.ready().cloned() else { return Vec::new() };
                let files = shown.files.iter().enumerate().skip(range.start).take(range.len());
                files.map(|(index, file)| div().w_full().child(this.line(index, file, window, cx))).collect()
            });
            let list = uniform_list("lines", shown.files.len(), lines).track_scroll(&self.scroll).size_full();
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.names_of_columns(cx))
                .child(div().flex_1().min_h_0().pt(px(4.)).child(list))
                .into_any_element();
        }
        let count = shown.files.len() + usize::from(shown.photos.is_some());
        if count == 0 {
            return self.nothing(cx);
        }
        let list = side_width("file-places-list", 208., cx);
        let width = page_width(window, cx).as_f32() - list - 2. * EDGE;
        let columns = ((width + GAP) / (CARD + GAP)).floor().max(1.) as usize;
        self.columns = columns;
        let list = cx.processor(move |this: &mut Self, rows, window, cx| this.rows(rows, columns, window, cx));
        uniform_list("files", count.div_ceil(columns), list).track_scroll(&self.scroll).size_full().into_any_element()
    }
}

/// What a card looks like, whatever is on it.
fn card() -> gpui_kit::Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .h(px(CARD_HEIGHT))
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
}

fn path_of(showing: &Showing) -> &[(Uuid, SharedString)] {
    match showing {
        Showing::Folder(_, path) => path,
        _ => &[],
    }
}

pub fn as_photo(file: &File) -> Option<WallPhoto> {
    matches!(file.kind, FileKind::Photo | FileKind::Video).then(|| WallPhoto {
        id: file.id,
        space: file.space,
        video: file.kind == FileKind::Video,
        seconds: file.seconds,
        width: file.width,
        height: file.height,
        taken_at: file.taken_at,
        glimpse: file.glimpse.clone(),
    })
}

/// For the search for everything: files, and photos by what is on them.
fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let (session, words) = (Account::session(cx), words.to_owned());
    let answer = online(cx, async move { session.search(None, &words).await });
    cx.spawn(async move |_| {
        let Ok(found) = answer.await else { return Vec::new() };
        let hits = found.files.into_iter().take(8).map(|file| {
            let (icon, what) = match file.kind {
                FileKind::Folder => (Icon::Folder, "Folder".to_owned()),
                FileKind::Photo => (Icon::Photos, words::ago(file.taken_at).to_string()),
                FileKind::Video => (Icon::Video, words::ago(file.taken_at).to_string()),
                FileKind::File => (Icon::File, words::size(file.size as i64).to_string()),
            };
            Hit {
                icon,
                color: None,
                title: file.name.clone().into(),
                note: what.into(),
                open: Rc::new(move |_, cx| show(&file, cx)),
            }
        });
        hits.collect()
    })
}

/// Opens a file from anywhere in the app.
fn show(file: &File, cx: &mut App) {
    if file.kind == FileKind::Photo && file.has_preview {
        return crate::viewer::reopen(&file.id.to_string(), cx);
    }
    let file = file.clone();
    let show = move |window: &mut Window, cx: &mut App| {
        keep_in(window, cx, FilesPage::new).update(cx, |page, cx| match file.kind {
            FileKind::Folder => {
                page.go(Showing::Folder(file.space, vec![(file.id, file.name.clone().into())]), window, cx);
            }
            _ => page.click(&file, window, cx),
        });
    };
    go_to_and(FILES.id, show, cx);
}

fn things(count: u64) -> String {
    match count {
        0 => "Empty".into(),
        1 => "1 thing".into(),
        count => format!("{count} things"),
    }
}

async fn fetch(session: Session, showing: Showing) -> Result<Shown, Error> {
    let (space, path) = match showing {
        Showing::Trash => return Ok(Shown { files: session.trash().await?, photos: None }),
        Showing::Found(text) => return Ok(Shown { files: session.search(None, &text).await?.files, photos: None }),
        Showing::Folder(space, path) => (space, path),
    };
    let parent = path.last().map(|folder| folder.0);
    let all = async {
        let mut files = Vec::new();
        loop {
            let page = session.files(space, parent, files.len()).await?;
            if page.is_empty() {
                return Ok::<_, Error>(files);
            }
            files.extend(page);
        }
    };
    let photos = async {
        if parent.is_some() {
            return Ok(None);
        }
        let mut wall = session.wall().await?;
        wall.retain(|photo| photo.space == space);
        let count = wall.len();
        let newest = wall.into_iter().filter(|photo| photo.glimpse.is_some()).take(3).collect();
        Ok((count > 0).then_some(Photos { count, newest }))
    };
    let (files, photos) = tokio::try_join!(all, photos)?;
    Ok(Shown { files, photos })
}

/// What can be done with a file.
#[derive(Clone, Copy)]
enum Deed {
    Open,
    Apart,
    Save,
    Rename,
    Share,
    Hide,
    Trash,
    BringBack,
    Erase,
}

impl Deed {
    /// Whether it makes sense for more than one.
    fn for_many(self) -> bool {
        !matches!(self, Self::Open | Self::Apart | Self::Save | Self::Rename)
    }

    fn looks(self) -> (Icon, &'static str) {
        match self {
            Self::Open => (Icon::Eye, "Open"),
            Self::Apart => (Icon::Apart, "Open in its own window"),
            Self::Save => (Icon::Download, "Save a copy"),
            Self::Rename => (Icon::Edit, "Rename"),
            Self::Share => (Icon::People, "Share with everyone at home"),
            Self::Hide => (Icon::Lock, "Only for me"),
            Self::Trash => (Icon::Delete, "Move to the trash"),
            Self::BringBack => (Icon::Undo, "Put it back"),
            Self::Erase => (Icon::Delete, "Delete for good"),
        }
    }

    fn picked(self) -> Picked {
        let (icon, text) = self.looks();
        let picked = Picked::from(text).icon(icon);
        if matches!(self, Self::Rename | Self::Trash | Self::Erase) { picked.divided() } else { picked }
    }
}

/// What follows the pointer while something is dragged.
struct Carried {
    files: Arc<[File]>,
    grabbed: Point<Pixels>,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let (icon, name) = match &*self.files {
            [file] => {
                let icon = match file.kind {
                    FileKind::Folder => Icon::Folder,
                    FileKind::Photo => Icon::Photos,
                    FileKind::Video => Icon::Video,
                    FileKind::File => Icon::File,
                };
                (icon, file.name.clone())
            }
            files => (Icon::Folder, things(files.len() as u64)),
        };
        // It is drawn outside of everything, so it has no font yet.
        div().font_family(style.text_font.clone()).pl(self.grabbed.x + px(10.)).pt(self.grabbed.y + px(6.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(42.))
                .px(px(16.))
                .max_w(px(280.))
                .rounded_full()
                .bg(style.colors.flyout)
                .border_1()
                .border_color(style.colors.glow_border)
                .shadow_lg()
                .child(icon.size(px(16.)).text_color(style.colors.accent_text))
                .child(div().text_strong(&style).truncate().child(name)),
        )
    }
}

/// Asks before something is gone for good.
struct Sure {
    page: gpui_kit::WeakEntity<FilesPage>,
    files: Vec<File>,
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, files) = (self.page.clone(), self.files.clone());
        let words = "Nobody can bring it back after this, and it also leaves your backups.";
        div().flex().flex_col().gap(px(18.)).child(div().text_body(&cx.style()).child(words)).child(dialog_buttons(
            Button::new("erase", "Delete").kind(Kind::Primary).on_click(move |_, window, cx| {
                close_dialog(window, cx);
                let _ = page.update(cx, |page, cx| {
                    page.call_each(&files, cx, |session, id| async move { session.erase(id).await });
                });
            }),
            Button::new("keep", "Keep it").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

impl Render for FilesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let arrived = self.arrived.at(window, cx);
        let content = self.content(window, cx);
        let page = div()
            .id("files-page")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    // On nothing. A click on something chooses that right after.
                    if !event.modifiers.modified() && this.chosen.len() == 1 {
                        this.chosen.clear();
                        cx.notify();
                    }
                    window.focus(&this.focus, cx);
                }),
            )
            .children(self.trouble.clone().map(|words| {
                div().px(px(EDGE)).pt(px(12.)).child(Notice::new(Tone::Critical, "That did not work").text(words))
            }))
            .child(div().flex_1().min_h_0().opacity(arrived).child(
                div().size_full().pt(px(if self.as_list { 0. } else { 12. } + 10. * (1. - arrived))).child(content),
            ))
            .child(self.status(cx))
            .children(self.actions(window, cx))
            .child(self.uploads.clone())
            .children(self.viewer.clone());
        let page = match self.showing.target() {
            Some(target) => drop_zone(page, self.uploads.clone(), Some(target), false, cx),
            None => page,
        };
        let room = page_width(window, cx) - px(side_width("file-places-list", 208., cx));
        let screen = screen(self.toolbar(room, cx), page, cx);
        div().size_full().flex().child(self.places(window, cx)).child(div().flex_1().min_w_0().h_full().child(screen))
    }
}
