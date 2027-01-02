//! The files of the family and one's own, the way people know it from their computer: a path and a tree to go through,
//! several ways to look at a folder, and everything that keys and dragging usually do.

mod aside;
mod bar;
mod commands;
mod deeds;
mod grid;
pub mod habits;
mod items;
mod keys;
mod pages;
pub mod places;
mod preview;
mod tree;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, DragMoveEvent, Entity, ExternalPaths, FocusHandle, MouseButton, MouseDownEvent,
    NavigationDirection, Pixels, Point, Role, SharedString, Subscription, Task, UniformListScrollHandle, Window, div,
    px,
};
use hub_app::{
    Account, AttachmentsOf, Create, DraggedFiles, InTab, Loaded, Part, Print, Section, Seen, Taker, TasksOf, Thing,
    Turns, failure, follow_players, go_to_part, keep_in, kept_in, on_change, online, open, open_tab, open_window, show,
    show_and, soon,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Destination, File, FileKind, FileVersion, WallPhoto, Within,
        notices::{self, ThingKind},
        to_dos::Source,
    },
};
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, AfterClick, Chosen, Icon, JustClosed, Lasso, ListKeys, Notice, Order, Reachable, StyledText, Tone,
    glass, is_text, list_room, on_page, page_width, side_width, smooth, wide, with_list,
};
use hub_views::{
    files::{
        order::{self, Column},
        places::Where,
        things,
    },
    photos::called,
};
use jiff::tz::TimeZone;
use uuid::Uuid;

use crate::{
    bring::{open_at, save},
    document,
    organizer::Organizer,
    pick::ask_for_files,
    pictures::{Pictures, open_file},
    print::{can_print, print_files},
    roll::{Roll, Turned},
    uploads::{Goes, Uploads, drop_zone, only_while_dragging, takes_drops},
    viewer::one_of,
};
use bar::Typing;
use habits::{Habits, View};
pub use pages::Pages;
use places::{AllFolders, icon};
use preview::Preview;

const TRASH: &str = "Trash";

pub const FILES: Section = Section::new("files", "Files", Icon::Folder, |window, cx| {
    let page = keep_in(window, cx, Explorer::new);
    window.focus(&page.read(cx).focus.clone(), cx);
    page.into()
})
.seen(Seen::Each)
.about("Documents and folders on your hub")
.also("papers, pdf, google drive, dropbox, onedrive, dokumenter, filer")
.parts(&[Part::of(TRASH, Icon::Delete)
    .also("deleted photos, deleted files, recycle bin, undelete, restore a file, get a photo back, papirkurv, slettede bilder")
    .entered(|window, cx| keep_in(window, cx, Explorer::new).update(cx, |page, cx| page.go(Where::Trash, window, cx)))])
.size(SIZE.0, SIZE.1)
.things(thing)
.takes(|_, cx| {
    let words =
        if Organizer::of(cx).read(cx).is_allowed() { "Organize automatically" } else { "Upload to your private files" };
    vec![Taker::new(Icon::Folder, "Files", words, |paths, cx| save(paths, None, cx))]
})
.creates(
    Create::of("New folder", |window, cx| {
        keep_in(window, cx, Explorer::new).update(cx, |page, cx| page.make_folder(cx));
    })
    .also("ny mappe"),
)
.also_creates(&[
    Create::of("Upload files", |window, cx| {
        // The page shows what becomes of them.
        keep_in(window, cx, Explorer::new);
        ask_for_files(window, cx);
    })
    .also("add document, save a paper, upload pdf, scan, store a contract, last opp"),
    Create::of("New text file", |window, cx| {
        // Nobody sees where it goes before it is there, so only they can see it.
        keep_in(window, cx, Explorer::new).update(cx, |page, cx| {
            let place = Where::Top(Audience::Private);
            page.go(place.clone(), window, cx);
            page.make_text_file_in(&place, cx);
        });
    })
    .also("new document, write a document, write a letter, text file, word, nytt dokument, skriv et brev, notat"),
])
.opens(|thing, _| {
    let file = Some(thing.id).filter(|_| thing.source == "files" && thing.kind != "album")?;
    let spot = thing.spot.clone();
    Some(Rc::new(move |_, cx| open_at(file, spot.clone(), cx)))
});

const SIZE: (f32, f32) = (1180., 760.);

/// Opens the files of a group, or of whoever else can see them.
pub fn show_files(space: Audience, cx: &mut App) {
    show_place(Where::Top(space), cx);
}

/// Shows everything that somebody deleted, photos too.
pub fn go_to_trash(cx: &mut App) {
    go_to_part(FILES.id, TRASH, cx);
}

/// A place in the files, for a window or a tab.
fn thing(place: &str, cx: &mut App) -> Option<Thing> {
    Where::from_key(place).map(|place| thing_at(place, cx))
}

fn thing_at(place: Where, cx: &mut App) -> Thing {
    let name = AllFolders::of(cx).read(cx).name(&place);
    let make = {
        let place = place.clone();
        move |window: &mut Window, cx: &mut App| {
            keep_in(window, cx, |window, cx| Explorer::at(place.clone(), window, cx))
        }
    };
    Thing::new(key_of(&place), name, icon(&place), SIZE, make)
}

/// The household is where the section begins, and nobody comes back to a search.
fn key_of(place: &Where) -> SharedString {
    match place {
        Where::Top(Audience::Home) | Where::Found(_) => FILES.id.into(),
        place => format!("{}:{}", FILES.id, place.key()).into(),
    }
}

const TREE: (&str, f32) = ("file-places-list", 216.);
const ASIDE: (&str, f32) = ("file-aside", 280.);

/// Somewhere to go back to, as it was.
struct Step {
    place: Where,
    chosen: Option<Uuid>,
    scrolled: Point<Pixels>,
}

/// A file that is getting another name where it stands.
struct Renaming {
    id: Uuid,
    /// It is a new text file, and whoever has named it wants to write.
    is_new_note: bool,
    input: Entity<InputState>,
    _done: Subscription,
}

pub struct Explorer {
    here: Where,
    back: Vec<Step>,
    ahead: Vec<Step>,
    shown: Loaded<Arc<Vec<File>>>,
    /// What was in the places before, to show it at once.
    seen: HashMap<Where, Arc<Vec<File>>>,
    loads: Turns<Self>,
    /// To where somebody wants to go, while that is on its way.
    going: Option<(Where, Task<()>)>,
    folders: Entity<AllFolders>,
    habits: Entity<Habits>,
    /// The folders whose insides the tree shows.
    unfolded: HashSet<Where>,
    just_folded: JustClosed<Where>,
    /// The keys of the tree.
    tree_keys: ListKeys,
    /// The folder that was opened with its pin over the tree, and not in the tree.
    from_pin: Option<Uuid>,
    /// How many are next to each other, for the arrow keys.
    columns: usize,
    /// What the list says about each file, after its name.
    with_columns: Option<Vec<Column>>,
    chosen: Chosen,
    /// Things to choose as soon as they are here.
    expected: Vec<Uuid>,
    /// Something new that wants a name as soon as it is here.
    unnamed: Option<Uuid>,
    renaming: Option<Renaming>,
    lasso: Option<Lasso<Uuid>>,
    /// The letters somebody types to get to a file.
    letters: (String, Instant),
    /// The path while somebody types it.
    typing: Option<Typing>,
    /// On its way to be opened by another program.
    opening: Option<Uuid>,
    /// The first lines of the file that is shown at the side, with its size and when it was changed.
    lines: Option<((Uuid, u64, jiff::Timestamp), Option<SharedString>)>,
    /// What is in the document that is shown at the side, and whether all of it is shown.
    enclosed: Option<(Uuid, Arc<Vec<File>>)>,
    /// What the file at the side held before.
    versions: Vec<FileVersion>,
    all_enclosed: bool,
    /// What people have to do because of the file that is shown at the side.
    tasks: Option<Entity<TasksOf>>,
    /// What the chosen file is attached to.
    attachments: Option<Entity<AttachmentsOf>>,
    /// What the window with one of these pictures goes through, once there is one.
    roll: Option<Entity<Roll>>,
    /// The file that is shown large above the others.
    preview: Option<Preview>,
    search: Entity<InputState>,
    searching: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// Where each file goes when the order changes.
    order: Order<Uuid>,
    pictures: Entity<Pictures>,
    uploads: Entity<Uploads>,
    organizer: Entity<Organizer>,
    /// Files of this computer are held over the place for whatever the assistant is to organize.
    is_over_organizer: bool,
    trouble: Option<SharedString>,
    /// What was just done, and whether it can be taken back.
    said: Option<SharedString>,
    saying: Option<Task<()>>,
    /// What the tab says, so that it hears only of changes.
    told: Option<(SharedString, SharedString)>,
    /// Whether something was cut or copied that can be put here. Asking the system for that takes time, so it is only
    /// done when somebody comes back from another program.
    has_held: bool,
    focus: FocusHandle,
}

impl Explorer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::at(Where::Top(Audience::Home), window, cx)
    }

    fn at(here: Where, window: &mut Window, cx: &mut Context<Self>) -> Self {
        follow_players(cx);
        keys::init(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.search_soon(window, cx),
            InputEvent::PressEnter { .. } => window.focus(&this.focus, cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
        })
        .detach();
        let uploads = Uploads::of(cx);
        let (folders, habits, organizer) = (AllFolders::of(cx), Habits::of(cx), Organizer::of(cx));
        cx.observe(&organizer, |_, _, cx| cx.notify()).detach();
        cx.observe(&uploads, |_, _, cx| cx.notify()).detach();
        cx.observe(&folders, |_, _, cx| cx.notify()).detach();
        cx.observe(&habits, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            here,
            back: Vec::new(),
            ahead: Vec::new(),
            shown: Loaded::Loading,
            seen: HashMap::new(),
            loads: Turns::new(Self::fetch),
            going: None,
            folders,
            habits,
            unfolded: HashSet::from([Where::Top(Audience::Home), Where::Top(Audience::Private)]),
            just_folded: JustClosed::default(),
            tree_keys: ListKeys::new("Folders", cx),
            from_pin: None,
            columns: 1,
            with_columns: None,
            chosen: Chosen::default(),
            expected: Vec::new(),
            unnamed: None,
            renaming: None,
            lasso: None,
            letters: (String::new(), Instant::now()),
            typing: None,
            opening: None,
            lines: None,
            enclosed: None,
            versions: Vec::new(),
            all_enclosed: false,
            tasks: None,
            attachments: None,
            roll: None,
            preview: None,
            search,
            searching: None,
            scroll: UniformListScrollHandle::new(),
            order: Order::default(),
            pictures: Pictures::of(cx),
            uploads,
            organizer,
            is_over_organizer: false,
            trouble: None,
            said: None,
            saying: None,
            told: None,
            has_held: false,
            focus,
        };
        this.has_held = this.can_paste(cx);
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.has_held = this.can_paste(cx);
                cx.notify();
            }
        })
        .detach();
        this.load(cx);
        on_change(cx, &["files"], |this, cx| this.load(cx));
        this
    }

    fn files(&self) -> &[File] {
        self.shown.ready().map_or(&[], |files| files)
    }

    /// Nothing until it is known: a folder that is still loading isn't empty.
    fn how_many(&self) -> String {
        self.shown.ready().map(|files| things(files.len())).unwrap_or_default()
    }

    fn ids(&self) -> Vec<Uuid> {
        self.files().iter().map(|file| file.id).collect()
    }

    /// Fetches what is shown again.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.loads.take(cx);
    }

    fn fetch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        const PAUSE: Duration = Duration::from_millis(250);
        let here = self.here.clone();
        let space = self.folders.read(cx).target(&here).map(|target| target.space);
        let answer = online(cx, fetch(Account::session(cx), here.clone(), space));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let is_current = this.update(cx, |this, cx| {
                // Somebody may have gone somewhere else by now.
                if this.here != here {
                    return false;
                }
                match answer {
                    Ok(files) => this.show(files, cx),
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
            if is_current.unwrap_or(false) {
                cx.background_executor().timer(PAUSE).await;
            }
        })
    }

    fn show(&mut self, mut files: Vec<File>, cx: &mut Context<Self>) {
        let look = self.habits.read(cx).look(&self.here);
        if let Some(by) = look.by {
            order::sort(&mut files, by, look.down);
        }
        self.chosen.keep(files.iter().map(|file| file.id));
        let expected = |id: &Uuid| files.iter().any(|file| file.id == *id);
        if !self.expected.is_empty() && self.expected.iter().all(expected) {
            self.chosen.choose_all(std::mem::take(&mut self.expected));
            let first = files.iter().position(|file| self.chosen.contains(&file.id));
            self.bring_into_view(first.unwrap_or(0));
        }
        let files = Arc::new(files);
        // A few hundred folders are nothing to remember, but they should not become more and more.
        if self.seen.len() > 200 {
            self.seen.clear();
        }
        self.seen.insert(self.here.clone(), files.clone());
        if let Some(roll) = &self.roll {
            roll.update(cx, |roll, cx| roll.change(photos_of(&files), cx));
        }
        self.shown = Loaded::Ready(files);
        self.look_aside(cx);
    }

    /// Puts what is there in another order.
    fn sort_again(&mut self, cx: &mut Context<Self>) {
        self.seen.remove(&self.here);
        match self.habits.read(cx).look(&self.here).by {
            Some(_) => {
                let files = self.files().to_vec();
                self.show(files, cx);
            }
            None => self.load(cx),
        }
        cx.notify();
    }

    fn step_here(&self) -> Step {
        let scrolled = self.scroll.0.borrow().base_handle.offset();
        Step { place: self.here.clone(), chosen: self.chosen.last(), scrolled }
    }

    /// Goes somewhere new.
    fn go(&mut self, to: Where, window: &mut Window, cx: &mut Context<Self>) {
        if to == self.here {
            self.stop_typing(window, cx);
            return window.focus(&self.focus, cx);
        }
        // What was found belongs to a word that is gone then.
        if !matches!(self.here, Where::Found(_)) || !matches!(to, Where::Found(_)) {
            let step = self.step_here();
            // They may still be on their way from here to somewhere else.
            if self.back.last().is_none_or(|last| last.place != step.place) {
                self.back.push(step);
            }
        }
        self.ahead.clear();
        // Up, the folder that somebody comes from is chosen.
        let from = self.folders.read(cx).way_to(&self.here);
        let inner = from.iter().position(|step| *step == to).and_then(|at| from.get(at + 1));
        let chosen = inner.and_then(|step| if let Where::Folder(id) = step { Some(*id) } else { None });
        self.arrive(Step { place: to, chosen, scrolled: Point::default() }, window, cx);
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(step) = self.back.pop() {
            let here = self.step_here();
            self.ahead.push(here);
            self.arrive(step, window, cx);
        }
    }

    fn go_ahead(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(step) = self.ahead.pop() {
            let here = self.step_here();
            self.back.push(here);
            self.arrive(step, window, cx);
        }
    }

    fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(up) = self.folders.read(cx).up(&self.here) {
            self.go(up, window, cx);
        }
    }

    /// Goes there as soon as it's known what is there. Until then, everything stays as it is.
    fn arrive(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.seen.contains_key(&step.place) {
            self.going = None;
            return self.turn_to(step, window, cx);
        }
        let space = self.folders.read(cx).target(&step.place).map(|target| target.space);
        let answer = online(cx, fetch(Account::session(cx), step.place.clone(), space));
        let to = step.place.clone();
        let going = cx.spawn_in(window, async move |this, cx| {
            let answer = soon(answer, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Ok(files)) = answer {
                    this.seen.insert(step.place.clone(), Arc::new(files));
                }
                this.turn_to(step, window, cx);
            });
        });
        self.going = Some((to, going));
        // The tree shows at once where they go.
        cx.notify();
    }

    fn turn_to(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_typing(window, cx);
        self.renaming = None;
        self.searching = None;
        let word = if let Where::Found(word) = &step.place { word.clone() } else { String::new() };
        if self.search.read(cx).value().trim() != word {
            self.search.update(cx, |search, cx| search.set_value(word, window, cx));
        }
        self.here = step.place;
        self.roll = None;
        self.going = None;
        self.trouble = None;
        self.said = None;
        self.lines = None;
        self.chosen.clear();
        self.scroll = UniformListScrollHandle::new();
        self.scroll.0.borrow().base_handle.set_offset(step.scrolled);
        // The tree opens up to where somebody is, and leaves open what they opened.
        let mut way = self.folders.read(cx).way_to(&self.here);
        way.pop();
        self.unfolded.extend(way);
        self.expected = step.chosen.into_iter().collect();
        match self.seen.get(&self.here).cloned() {
            Some(files) => self.show(files.to_vec(), cx),
            None => self.shown = Loaded::Loading,
        }
        self.load(cx);
        // Whoever goes through the tree with the keys goes on there.
        if !self.tree_keys.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn search_soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().trim().to_owned();
        if matches!(&self.here, Where::Found(now) if *now == text) {
            return;
        }
        let searching = matches!(self.here, Where::Found(_));
        if text.is_empty() && !searching {
            return;
        }
        self.searching = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if text.is_empty() {
                    return this.go_back(window, cx);
                }
                if searching {
                    // What was found before stays until there is something new.
                    this.here = Where::Found(text);
                } else {
                    return this.go(Where::Found(text), window, cx);
                }
                this.load(cx);
                cx.notify();
            });
        }));
    }

    /// Opens something: a folder here, a photo large, a text in a window of its own, and everything else in the program
    /// somebody likes to use for it.
    fn click(&mut self, file: &File, window: &mut Window, cx: &mut Context<Self>) {
        match file.kind {
            // Nothing in the trash opens. The menu says what can be done.
            _ if self.here == Where::Trash => {}
            FileKind::Folder => {
                self.folders.update(cx, |folders, _| folders.learn(file));
                self.go(Where::Folder(file.id), window, cx);
            }
            _ if file.is_picture() && file.has_preview => self.look_at(file.id, cx),
            _ if !open::can_open(&file.name) => self.save(vec![file.clone()], window, cx),
            _ => self.open(file, cx),
        }
    }

    /// Shows a picture large, in a window of its own. The others from here are next to it.
    fn look_at(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let roll = self.roll.get_or_insert_with(|| {
            let roll = cx.new(|_| Roll::new(photos_of(self.shown.ready().map_or(&[], |files| files))));
            cx.subscribe(&roll, |this, roll, Turned(photo), cx| {
                // Whoever has gone somewhere else since then stays there.
                let is_here = this.roll.as_ref() == Some(&roll);
                if let Some(index) = this.files().iter().position(|file| file.id == *photo).filter(|_| is_here) {
                    this.chosen.only(*photo);
                    this.bring_into_view(index);
                    this.look_aside(cx);
                    cx.notify();
                }
            })
            .detach();
            roll
        });
        if let Some(thing) = one_of(roll, id, cx) {
            show(thing, cx);
        }
    }

    fn open(&mut self, file: &File, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let opened = open_file(file, cx);
        self.wait_for(file.id, opened, cx);
    }

    fn wait_for(&mut self, file: Uuid, opened: Task<Result<(), Error>>, cx: &mut Context<Self>) {
        self.opening = Some(file);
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

    /// In the order they are shown in.
    fn all_chosen(&self) -> Vec<File> {
        self.files().iter().filter(|file| self.chosen.contains(&file.id)).cloned().collect()
    }

    /// What somebody means by pointing at a file: all that are chosen if it is one of them.
    fn meant(&self, file: &File) -> Vec<File> {
        if self.chosen.contains(&file.id) { self.all_chosen() } else { vec![file.clone()] }
    }

    /// Opens a place next to this one.
    fn open_apart(&mut self, place: Where, as_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let thing = thing_at(place, cx);
        if as_tab { open_tab(thing, window, cx) } else { open_window(thing, cx) }
    }

    fn bring_into_view(&self, index: usize) {
        self.scroll.scroll_to_item(index / self.columns.max(1), gpui_kit::ScrollStrategy::Nearest);
    }

    fn whole_room(&self, window: &Window, cx: &App) -> f32 {
        page_width(window, cx).as_f32() - list_room(TREE.0, TREE.1, window, cx)
    }

    /// How wide the files can be, next to the tree and to what is shown at the side.
    fn room(&self, window: &Window, cx: &App) -> f32 {
        let aside = if self.has_aside(window, cx) { side_width(ASIDE.0, ASIDE.1, cx) } else { 0. };
        self.whole_room(window, cx) - aside
    }

    fn has_aside(&self, window: &Window, cx: &App) -> bool {
        self.habits.read(cx).aside() && self.can_have_aside(window, cx)
    }

    /// In a narrow window the files need all there is.
    fn can_have_aside(&self, window: &Window, cx: &App) -> bool {
        page_width(window, cx) > wide(760.)
    }
}

fn photos_of(files: &[File]) -> Arc<Vec<WallPhoto>> {
    Arc::new(files.iter().filter_map(as_photo).collect())
}

pub fn as_photo(file: &File) -> Option<WallPhoto> {
    WallPhoto::of(file)
}

/// What stands for a file among others: the photo itself, or the first page of a document.
fn picture_of(file: &File) -> Option<WallPhoto> {
    file.has_preview.then(|| WallPhoto::first_page(file))
}

/// A file as a task knows it that is about it.
pub fn source_of(file: Uuid, title: impl Into<String>, audience: Audience) -> Source {
    Source { thing: about(file), title: title.into(), audience }
}

/// The same for one of the photos, which have no names that people know.
pub fn source_of_photo(photo: &WallPhoto) -> Source {
    source_of(photo.id, called(photo, &TimeZone::system()), photo.space)
}

pub fn about(file: Uuid) -> notices::Thing {
    notices::Thing::new(ThingKind::File, file)
}

/// Opens a file from anywhere in the app.
pub fn open_from_anywhere(file: &File, cx: &mut App) {
    if file.is_picture() && file.has_preview {
        return crate::viewer::open_one(file.id, cx);
    }
    if file.kind == FileKind::Folder {
        return show_place(Where::Folder(file.id), cx);
    }
    if document::has_pages(file) {
        return document::open(file, None, cx);
    }
    if is_text(&file.name) {
        return open_file(file, cx).detach();
    }
    let file = file.clone();
    // It is also chosen where it lies, so that somebody sees where that is.
    let around = thing_at(Where::around(&file), cx);
    let open = move |window: &mut Window, cx: &mut App| {
        keep_in(window, cx, Explorer::new).update(cx, |page, cx| {
            page.expected = vec![file.within.as_ref().map_or(file.id, |within| within.file)];
            page.load(cx);
            page.click(&file, window, cx);
        });
    };
    show_and(around, Some(Box::new(open)), cx);
}

/// Opens the document that something is in.
pub fn open_document(within: &Within, cx: &mut App) {
    let (session, document) = (Account::session(cx), within.document);
    let answer = online(cx, async move { session.file(document).await });
    cx.spawn(async move |cx| {
        if let Ok(document) = answer.await {
            let _ = cx.update(|cx| open_file(&document, cx)).await;
        }
    })
    .detach();
}

/// Shows where the document lies that something is in.
pub fn show_document(space: Audience, within: &Within, cx: &mut App) {
    choose_in(Where::of(space, within.folder), within.file, cx);
}

/// Shows a place in the files.
pub fn show_place(place: Where, cx: &mut App) {
    show(thing_at(place, cx), cx);
}

/// Shows where a file lies.
pub fn show_in_folder(file: &File, cx: &mut App) {
    choose_in(Where::around(file), file.within.as_ref().map_or(file.id, |within| within.file), cx);
}

/// Goes to a place in the page with files that somebody clicked in, and chooses a file there. From everywhere else, it
/// opens like any other place.
pub fn go_from_here(place: Where, file: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let Some(page) = kept_in::<Explorer>(window, cx) else {
        return match file {
            Some(file) => choose_in(place, file, cx),
            None => show_place(place, cx),
        };
    };
    page.update(cx, |page, cx| {
        page.go(place, window, cx);
        if let Some(file) = file {
            page.expected = vec![file];
            page.load(cx);
        }
    });
}

fn choose_in(place: Where, file: Uuid, cx: &mut App) {
    let around = thing_at(place, cx);
    let choose = move |window: &mut Window, cx: &mut App| {
        keep_in(window, cx, Explorer::new).update(cx, |page, cx| {
            page.expected = vec![file];
            page.load(cx);
        });
    };
    show_and(around, Some(Box::new(choose)), cx);
}

pub fn icon_of(file: &File) -> Icon {
    match file.kind {
        FileKind::Folder => Icon::Folder,
        FileKind::Photo => Icon::Photos,
        FileKind::Video => Icon::Video,
        FileKind::Enclosed if file.is_picture() => Icon::Photos,
        FileKind::Enclosed if file.is_video() => Icon::Video,
        FileKind::File | FileKind::Part | FileKind::Enclosed => Icon::File,
    }
}

/// `space` is whose folder it is, if that is known.
async fn fetch(session: Session, place: Where, space: Option<Audience>) -> Result<Vec<File>, Error> {
    let (space, parent) = match (place, space) {
        (Where::Trash, _) => return session.trash().await,
        (Where::Recent, _) => return session.recent().await,
        (Where::Found(text), _) => return Ok(session.search(None, &text, None).await?.files),
        (Where::Top(space), _) => (space, None),
        (Where::Folder(id), Some(space)) => (space, Some(id)),
        (Where::Folder(id), None) => (session.file(id).await?.space, Some(id)),
    };
    everything_in(&session, Destination { space, parent }).await
}

/// All files and folders in a folder, without what is in those.
pub(crate) async fn everything_in(session: &Session, at: Destination) -> Result<Vec<File>, Error> {
    let mut files = Vec::new();
    loop {
        let page = session.files(at.space, at.parent, files.len()).await?;
        if page.is_empty() {
            return Ok(files);
        }
        files.extend(page);
    }
}

impl Explorer {
    /// Where to drop files so that the assistant finds a place for them. Everywhere else, they go into the folder.
    fn organized_drop(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(28.);
        let over = cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
            let is_over = event.bounds.contains(&event.event.position);
            if std::mem::replace(&mut this.is_over_organizer, is_over) != is_over {
                cx.notify();
            }
        });
        let words = div()
            .min_w_0()
            .child(div().text_strong(&style).child("Organize automatically"))
            .child(div().text_caption(&style).text_color(c.text_secondary).child("Drop here instead of this folder"));
        let land = takes_drops(&self.uploads, Goes::Organized, false, cx)
            .on_drag_move(over)
            .relative()
            .rounded(radius)
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(28.))
            .py(px(18.))
            .child(Icon::Assistant.size(px(28.)).text_color(c.accent_text))
            .child(words);
        let land = div().relative().rounded(radius).child(glass(radius)).child(land);
        // The card in the corner would cover it.
        let has_card = self.uploads.read(cx).has_card() || self.organizer.read(cx).has_card();
        let place = only_while_dragging().flex().items_end().p(px(24.));
        place.map(|this| if has_card { this.justify_start() } else { this.justify_center() }).child(land)
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.name_what_is_new(window, cx);
        let now = (key_of(&self.here), SharedString::from(self.folders.read(cx).name(&self.here)));
        if !now.1.is_empty() && self.told.as_ref() != Some(&now) {
            InTab::here(window, cx).shows(now.0.clone(), now.1.clone(), icon(&self.here), window, cx);
            self.told = Some(now);
        }
        let style = cx.style();
        let c = style.colors.clone();
        let preview = self.preview_layer(window, cx);
        let content = self.content(window, cx);
        let target = self.folders.read(cx).target(&self.here);
        let is_organized = self.organizer.read(cx).is_there();
        let is_over_folder = !(self.is_over_organizer && cx.has_active_drag());
        let files = div()
            .id("files")
            .relative()
            .size_full()
            .on_background_mouse_down(cx.listener(Self::press_on_nothing))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.menu_of_nothing(event.position, window, cx)
                }),
            )
            .when_some(target, |this, target| {
                let line = if is_over_folder { c.accent } else { gpui_kit::transparent_black() };
                this.border_2()
                    .border_color(gpui_kit::transparent_black())
                    .drag_over::<ExternalPaths>(move |this, _, _, _| this.border_color(line))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                        this.bring(paths.paths().to_vec(), target, window, cx);
                    }))
                    .on_drop(cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                        this.drop_on(dragged, target, window, cx);
                    }))
            })
            .child(content)
            .when(is_organized && target.is_some(), |this| this.child(self.organized_drop(cx)));
        let files = match target {
            None if is_organized && self.here != Where::Trash => {
                drop_zone(files, &self.uploads, Some(Goes::Organized), false, cx)
            }
            _ => files,
        };
        let files = match self.has_aside(window, cx) {
            true => self.aside(window, cx).lay(files, cx),
            false => div().size_full().child(files),
        };
        let page = div()
            .id("files-page")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(smooth("trouble-space").children(self.trouble.clone().map(|words| {
                let close = cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.trouble = None;
                    cx.notify();
                });
                let notice = Notice::new(Tone::Critical, "Something went wrong").text(words);
                div()
                    .id("trouble")
                    .px(px(16.))
                    .pt(px(12.))
                    .cursor_pointer()
                    .as_button("Dismiss", cx)
                    .on_click(close)
                    .child(notice)
            })))
            .child(div().flex_1().min_h_0().child(files));
        let top = self.toolbar(window, cx);
        let (status, uploads) = (self.status(window, cx), self.uploads.clone());
        let tree = self.tree(window, cx);
        let page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(top)
            .child(div().flex_1().min_h_0().w_full().child(page))
            .child(status)
            .child(uploads);
        let whole = with_list(tree, on_page(page), AfterClick::Goes, window, cx);
        div()
            .id("explorer")
            .role(Role::Group)
            .aria_label("Files")
            .key_context(keys::CONTEXT)
            .on_action(cx.listener(|this, _: &keys::MakeFolder, _, cx| this.make_folder(cx)))
            .on_action(cx.listener(|this, _: &Print, _, cx| {
                let files = this.all_chosen();
                if can_print(&files) {
                    print_files(&files, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &keys::LookHuge, _, cx| this.look_as(View::Huge, cx)))
            .on_action(cx.listener(|this, _: &keys::LookLarge, _, cx| this.look_as(View::Large, cx)))
            .on_action(cx.listener(|this, _: &keys::LookSmall, _, cx| this.look_as(View::Small, cx)))
            .on_action(cx.listener(|this, _: &keys::LookDetails, _, cx| this.look_as(View::Details, cx)))
            .relative()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.go_back(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.go_ahead(window, cx);
                }),
            )
            .child(whole)
            .children(preview)
    }
}
