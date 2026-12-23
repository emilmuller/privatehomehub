//! The files of the family and one's own: folders to click through, drag things into, and share.

use std::{ops::Range, sync::Arc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnimationExt, AnyElement, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Role, SharedString, SpringAnimation, SpringConfig, Task,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use hub_app::{Account, Loaded, Section, failure, go_to, on_change, online, open, words};
use hub_client::{
    Error, Session,
    protocol::{ChangeFile, Destination, File, FileKind, NewFolder, Space, WallPhoto},
};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Kind, Notice, Picked, Segmented, StyledText, Tone, close_dialog, dialog_buttons,
    menu, menu_at, nav_width, open_dialog, progress_ring,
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

pub const FILES: Section =
    Section::new("files", "Files", Icon::Folder, |window, cx| cx.new(|cx| FilesPage::new(window, cx)).into());

const TABS: &[&str] = &["For everyone", "Only me", "Trash"];
const EDGE: f32 = 36.;
const GAP: f32 = 14.;
/// A card is at least this wide.
const CARD: f32 = 176.;
const CARD_HEIGHT: f32 = 188.;
const PICTURE: f32 = 124.;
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
    /// What a right click was on, and where.
    asked: Option<(Vec<File>, Point<Pixels>)>,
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
            asked: None,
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
        self.asked = None;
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
            "escape" | "backspace" if self.asked.is_some() => self.asked = None,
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
        let form = cx.new(|cx| {
            NameForm::new("Name", "Rename", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let change = ChangeFile { name: Some(name), ..Default::default() };
                let _ = page.update(cx, |page, cx| page.change(id, change, cx));
            })
            .starting_with(&file.name, window, cx)
        });
        let focus = form.focus_handle(cx);
        open_dialog("Another name", px(440.), form, Some(focus), window, cx);
    }

    fn make_folder(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        let form = cx.new(|cx| {
            NameForm::new("Name", "Create", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let folder = NewFolder { space: target.space, parent: target.folder, name };
                let session = Account::session(cx);
                let _ = page.update(cx, |page, cx| {
                    page.call(cx, async move { session.create_folder(&folder).await.map(drop) });
                });
            })
        });
        let focus = form.focus_handle(cx);
        open_dialog("New folder", px(440.), form, Some(focus), window, cx);
    }

    fn erase(&mut self, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        let title = match files {
            [file] => format!("Delete “{}” for good?", file.name),
            files => format!("Delete {} for good?", things(files.len() as u64)),
        };
        let (page, files) = (cx.entity().downgrade(), files.to_vec());
        let sure = cx.new(|_| Sure { page, files });
        open_dialog(title, px(460.), sure, None, window, cx);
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
            _ => vec![Deed::Open, Deed::Save],
        };
        open.into_iter().chain([Deed::Rename, share, Deed::Trash]).collect()
    }

    fn act(&mut self, deed: Deed, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        match (deed, files) {
            (Deed::Open, [file]) => self.click(file, window, cx),
            (Deed::Save, [file]) => self.save(file, cx),
            (Deed::Rename, [file]) => self.rename(file, window, cx),
            // These are only offered for one.
            (Deed::Open | Deed::Save | Deed::Rename, _) => {}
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
        bar(files.len(), |_, _| buttons, none, window, cx)
    }

    fn header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let tab = match &self.showing {
            Showing::Folder(Space::Household, _) | Showing::Found(_) => 0,
            Showing::Folder(Space::Private, _) => 1,
            Showing::Trash => 2,
        };
        let this = cx.entity().downgrade();
        let tabs = Segmented::new("file-tabs", TABS, tab, move |index, window, cx| {
            let to = match index {
                0 => Showing::Folder(Space::Household, Vec::new()),
                1 => Showing::Folder(Space::Private, Vec::new()),
                _ => Showing::Trash,
            };
            let _ = this.update(cx, |this, cx| this.go(to, window, cx));
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(20.))
            .h(px(76.))
            .px(px(EDGE))
            .child(div().text_title(&style).child("Files"))
            .child(tabs)
            .child(div().flex_1())
            .child(
                div()
                    .w(px(300.))
                    .flex_shrink(1.)
                    .min_w(px(140.))
                    .child(Field::new(&self.search, "Search").bare().icon(Icon::Search)),
            )
            .children(self.showing.target().map(|target| {
                let uploads = self.uploads.clone();
                let page = cx.entity().downgrade();
                let options = vec![
                    Picked::from("New folder").icon(Icon::Folder),
                    Picked::from("Files from this computer").icon(Icon::File).divided(),
                    Picked::from("A folder with everything in it").icon(Icon::Upload),
                ];
                let trigger = Button::new("add", "Add").icon(Icon::Add).primary();
                menu("add-menu", trigger, Anchor::TopRight, options, move |index, window, cx| match index {
                    0 => {
                        let _ = page.update(cx, |page, cx| page.make_folder(target, window, cx));
                    }
                    1 => pick::ask_for(uploads.clone(), target, Wanted::Files, cx),
                    _ => pick::ask_for(uploads.clone(), target, Wanted::Folder, cx),
                })
            }))
    }

    /// Where we are, as a way back. Things can be dropped on every step of it.
    fn trail(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let row = div().flex().flex_none().items_center().gap(px(4.)).h(px(44.)).px(px(EDGE - 10.)).pb(px(10.));
        let quiet = |text: SharedString| div().px(px(10.)).text_caption(&style).child(text);
        let (space, path) = match &self.showing {
            Showing::Trash => {
                let words = "Things stay here for 30 days. Until then you can put them back.";
                return Some(row.child(quiet(words.into())).into_any_element());
            }
            Showing::Found(text) => {
                let count = self.shown.ready()?.files.len();
                let text = format!("{} for “{text}”", things(count as u64));
                return Some(row.child(quiet(text.into())).into_any_element());
            }
            Showing::Folder(_, path) if path.is_empty() => return None,
            Showing::Folder(space, path) => (*space, path),
        };
        let first = if space == Space::Household { "For everyone" } else { "Only me" };
        let mut steps = vec![(None, SharedString::from(first))];
        steps.extend(path.iter().map(|(id, name)| (Some(*id), name.clone())));
        let last = steps.len() - 1;
        let steps = steps.into_iter().enumerate().flat_map(|(depth, (id, name))| {
            let c = style.colors.clone();
            let step = div()
                .id(("step", depth))
                .px(px(10.))
                .h(px(32.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .text_body(&style)
                .child(name);
            let step = if depth == last {
                step.text_strong(&style)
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
        Some(row.children(steps.collect::<Vec<_>>()).into_any_element())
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
            .map(|it| photo(&it, false, px(11.), 1., &self.pictures, window, cx));
        let (name, inside) = (file.name.clone(), file.inside.unwrap_or_default());
        let text = match file.kind {
            FileKind::Folder => things(inside),
            _ => format!("{}, {}", words::size(file.size as i64), words::ago(file.trashed_at.unwrap_or(file.added_at))),
        };
        let asked = self.asked.as_ref().is_some_and(|(asked, _)| asked.iter().any(|file| file.id == id));
        let (chosen, choosing) = (self.chosen.contains(&id), !self.chosen.is_empty());
        let for_click = file.clone();
        let for_menu = file.clone();
        let for_button = file.clone();
        let trash = self.showing == Showing::Trash;
        let space = file.space;
        let glow = c.clone();

        card(&style)
            .id(id)
            .role(Role::Button)
            .aria_label(file.name.clone())
            .when(!trash, |this| this.cursor_pointer())
            .when(asked || chosen, |this| this.bg(c.glow).border_color(c.glow_border))
            .hover(|this| this.bg(c.control_hover))
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let keys = event.modifiers();
                if choosing || keys.secondary(cx) || keys.shift {
                    this.choose(index, keys.shift, cx);
                } else {
                    this.click(&for_click, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.asked = Some((this.meant(&for_menu), event.position));
                    cx.notify();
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
                    .h(px(CARD_HEIGHT - PICTURE - 14.))
                    .pl(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_strong(&style).truncate().child(file.name.clone()))
                            .child(div().text_caption(&style).truncate().child(text)),
                    )
                    .child(if self.opening == Some(id) {
                        div().p(px(8.)).child(progress_ring("opening", px(16.), cx)).into_any_element()
                    } else {
                        div()
                            .opacity(if is_hovered || asked { 1. } else { 0. })
                            .child(Button::icon_only((ElementId::from(id), "more"), Icon::More, "More").on_click(
                                cx.listener(move |this, event: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.asked = Some((this.meant(&for_button), event.position()));
                                    cx.notify();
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

    fn choose(&mut self, index: usize, range: bool, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.ready() else { return };
        self.chosen.choose(index, range, shown.files.iter().map(|file| file.id));
        cx.notify();
    }

    /// Stands for all photos, which have a place of their own.
    fn photos_card(&self, photos: &Photos, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const TILTED: [(f32, f32, f32); 3] = [(-30., 9., 0.78), (30., 9., 0.78), (0., 0., 1.)];
        let style = cx.style();
        let c = style.colors.clone();
        let prints = photos.newest.iter().rev().zip(TILTED.iter().skip(3 - photos.newest.len()));
        let prints = prints.map(|(it, (aside, down, size))| {
            let (width, height) = (92. * size, 84. * size);
            div()
                .absolute()
                .left(gpui_kit::relative(0.5))
                .ml(px(aside - width / 2.))
                .top(px(18. + down))
                .w(px(width))
                .h(px(height))
                .rounded(px(10.))
                .border_3()
                .border_color(gpui_kit::white())
                .shadow_md()
                .child(photo(it, false, px(7.), 1., &self.pictures, window, cx))
        });
        let prints: Vec<_> = prints.collect();
        card(&style)
            .id("all-photos")
            .role(Role::Link)
            .aria_label("Photos")
            .cursor_pointer()
            .hover(|this| this.bg(c.control_hover))
            .on_click(|_, _, cx| go_to("photos", cx))
            .child(div().relative().h(px(PICTURE)).children(prints))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h(px(CARD_HEIGHT - PICTURE - 14.))
                    .pl(px(8.))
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
        let count = shown.files.len() + usize::from(shown.photos.is_some());
        if count == 0 {
            return self.nothing(cx);
        }
        let width = (window.viewport_size().width - nav_width(window, cx)).as_f32() - 2. * EDGE;
        let columns = ((width + GAP) / (CARD + GAP)).floor().max(1.) as usize;
        let list = cx.processor(move |this: &mut Self, rows, window, cx| this.rows(rows, columns, window, cx));
        uniform_list("files", count.div_ceil(columns), list).track_scroll(&self.scroll).size_full().into_any_element()
    }
}

/// What a card looks like, whatever is on it.
fn card(style: &hub_ui::Style) -> gpui_kit::Div {
    let c = &style.colors;
    div()
        .relative()
        .flex()
        .flex_col()
        .h(px(CARD_HEIGHT))
        .p(px(6.))
        .rounded(px(17.))
        .bg(c.control)
        .border_1()
        .border_color(c.card_border)
}

fn path_of(showing: &Showing) -> &[(Uuid, SharedString)] {
    match showing {
        Showing::Folder(_, path) => path,
        _ => &[],
    }
}

fn as_photo(file: &File) -> Option<WallPhoto> {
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
        !matches!(self, Self::Open | Self::Save | Self::Rename)
    }

    fn looks(self) -> (Icon, &'static str) {
        match self {
            Self::Open => (Icon::Eye, "Open"),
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
                .child(icon.size(px(17.)).text_color(style.colors.accent_text))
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
        let asked = self.asked.clone().map(|(files, place)| {
            let deeds = self.deeds(&files);
            let options: Vec<Picked> = deeds.iter().map(|deed| deed.picked()).collect();
            let (page, closing) = (cx.entity().downgrade(), cx.entity().downgrade());
            menu_at(
                place,
                &options,
                move |index, window, cx| {
                    let _ = page.update(cx, |page, cx| page.act(deeds[index], &files, window, cx));
                },
                move |_, cx| {
                    let _ = closing.update(cx, |page, cx| {
                        page.asked = None;
                        cx.notify();
                    });
                },
                cx,
            )
        });
        let page = div()
            .id("files-page")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.header(cx))
            .children(self.trouble.clone().map(|words| {
                div().px(px(EDGE)).pb(px(12.)).child(Notice::new(Tone::Critical, "That did not work").text(words))
            }))
            .children(self.trail(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .opacity(arrived)
                    .child(div().size_full().pt(px(4. + 14. * (1. - arrived))).child(content)),
            )
            .children(self.actions(window, cx))
            .children(asked)
            .child(self.uploads.clone())
            .children(self.viewer.clone());
        match self.showing.target() {
            Some(target) => drop_zone(page, self.uploads.clone(), Some(target), false, cx),
            None => page,
        }
    }
}
