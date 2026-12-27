//! Files on their way to the hub. They keep going whatever page is open.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::FileType,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Context, Div, Entity, ExternalPaths, Global, Hsla, SharedString, Stateful, Window, div, px,
    relative,
};
use hub_app::{Account, AskHub, Doing, Offer, done_doing, failure, go_to, now_doing, seen_by, seen_by_icon};
use hub_client::{
    Error, Progress, Session,
    protocol::{Audience, Destination, File, FileKind, NewFolder, SameName, free_name},
};
use hub_ui::{
    ActiveStyle, Button, Icon, StyledText, Sure, glass,
    motion::{Appears, PROGRESS, follow},
    progress_ring,
};
use uuid::Uuid;

use crate::{
    files::{FILES, everything_in},
    organizer::Organizer,
    photos, pick,
};

/// For [`now_doing`].
const DOING: &str = "uploads";

/// At the same time. Two keep the line busy while the hub thinks about one of them.
const AT_ONCE: usize = 2;

/// Where files go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Goes {
    To(Destination),
    /// The assistant finds a place for each of them. Until then they are private.
    Organized,
}

impl From<Destination> for Goes {
    fn from(target: Destination) -> Self {
        Self::To(target)
    }
}

impl Goes {
    pub(crate) async fn upload(
        self,
        session: &Session,
        path: &Path,
        same_name: SameName,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        match self {
            Self::To(target) => session.upload_to(path, target, same_name, progress).await,
            Self::Organized => session.upload_unsorted(path, progress).await,
        }
    }
}

/// A file on this computer that is to be uploaded.
struct Found {
    path: PathBuf,
    goes: Goes,
    /// Whether the assistant finds a place for it or for the folder that it is in.
    is_organized: bool,
    size: u64,
    same_name: SameName,
    /// The folder has a file of this name.
    is_there: bool,
}

struct Item {
    id: usize,
    name: SharedString,
    path: PathBuf,
    goes: Goes,
    is_organized: bool,
    size: u64,
    same_name: SameName,
    sent: Arc<AtomicU64>,
    state: State,
}

enum State {
    Waiting,
    Sending,
    Done,
    Failed(SharedString),
}

pub struct Uploads {
    user: Uuid,
    items: Vec<Item>,
    last_id: usize,
    /// Folders are being read.
    looking: bool,
    watching: bool,
    /// The section where somebody asked for them.
    place: &'static str,
    /// What the assistant is to organize, which the [`Organizer`] does not know of yet: the files that are on the hub, and
    /// the folders that are still being filled.
    arrived: Vec<Uuid>,
    filling: Vec<Uuid>,
}

/// Under the question about files that are there already.
const REPLACE_ONE: &str = "If you replace it, you can restore the current file from its version history.";
const REPLACE_SEVERAL: &str = "If you replace them, you can restore the current files from their version history.";

struct Shared(Entity<Uploads>);

impl Global for Shared {}

impl Uploads {
    /// The uploads of whoever is signed in.
    pub fn of(cx: &mut App) -> Entity<Self> {
        let user = cx.global::<Account>().me.user_id;
        if let Some(Shared(uploads)) = cx.try_global::<Shared>()
            && uploads.read(cx).user == user
        {
            return uploads.clone();
        }
        let uploads = cx.new(|_| Self {
            user,
            items: Vec::new(),
            last_id: 0,
            looking: false,
            watching: false,
            place: FILES.id,
            arrived: Vec::new(),
            filling: Vec::new(),
        });
        cx.set_global(Shared(uploads.clone()));
        uploads
    }

    /// Uploads files, and folders with everything in them. `pictures` leaves out everything else. The window `asks_in` is
    /// where people choose what happens to files that are there already.
    pub fn add(
        &mut self,
        paths: Vec<PathBuf>,
        goes: impl Into<Goes>,
        pictures: bool,
        asks_in: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let goes = goes.into();
        self.looking = true;
        self.place = if pictures { photos::PHOTOS.id } else { FILES.id };
        let session = Account::session(cx);
        cx.ask(
            async move {
                let (mut found, mut folders) = (Vec::new(), Vec::new());
                let mut names = NamesThere::before(&session, &paths).await;
                for path in paths {
                    let result = match goes {
                        _ if pictures => {
                            let within = hub_tasks::spawn_blocking(move || pictures_in(&path)).await;
                            let within = within.unwrap_or_else(|crashed| Err(crashed.into()));
                            within.map(|paths| found.extend(paths.into_iter().map(|path| (path, goes))))
                        }
                        Goes::Organized if !path.is_dir() => {
                            found.push((path, goes));
                            Ok(())
                        }
                        Goes::Organized => organized_in(&session, path, &mut found, &mut folders).await,
                        Goes::To(target) => all_in(&session, path, target, &mut found).await,
                    };
                    if let Err(error) = result {
                        tracing::warn!(%error, "a folder could not be read completely");
                    }
                }
                let mut sized = Vec::new();
                for (path, to) in found {
                    let size = hub_disk::size(&path).await.unwrap_or_default();
                    let same_name = same_name(&path, to, pictures);
                    let is_there = same_name != SameName::Both && names.have(&session, &path, to).await;
                    let is_organized = goes == Goes::Organized;
                    sized.push(Found { path, goes: to, is_organized, size, same_name, is_there });
                }
                (sized, folders)
            },
            move |this, (found, folders), cx| {
                this.looking = false;
                this.filling.extend(folders);
                let (there, new) = found.into_iter().partition(|found| found.is_there);
                this.begin(new, cx);
                this.ask_about(there, asks_in, cx);
            },
        )
        .detach();
        cx.notify();
    }

    fn begin(&mut self, found: Vec<Found>, cx: &mut Context<Self>) {
        // What went well before is no longer interesting.
        if !self.busy() {
            self.items.clear();
        }
        for Found { path, goes, is_organized, size, same_name, .. } in found {
            self.last_id += 1;
            self.items.push(Item {
                id: self.last_id,
                name: path.file_name().unwrap_or_default().to_string_lossy().into_owned().into(),
                path,
                goes,
                is_organized,
                size,
                same_name,
                sent: Arc::default(),
                state: State::Waiting,
            });
        }
        self.send_more(cx);
        self.hand_over(cx);
        self.watch(cx);
        cx.notify();
    }

    /// Asks whether these are new versions of the files that have their names. Whoever cancels leaves them out.
    fn ask_about(&mut self, there: Vec<Found>, asks_in: AnyWindowHandle, cx: &mut Context<Self>) {
        let Some(first) = there.first() else { return };
        let (title, words) = match there.len() {
            1 => (format!("“{}” already exists", name_of(&first.path)), REPLACE_ONE),
            count => (format!("{count} files already exist"), REPLACE_SEVERAL),
        };
        let (this, there) = (cx.weak_entity(), Rc::new(RefCell::new(there)));
        let answer = move |way: usize, cx: &mut App| {
            let mut there = there.take();
            if way == 0 {
                there.iter_mut().for_each(|found| found.same_name = SameName::Replace);
            }
            let _ = this.update(cx, |this, cx| this.begin(there, cx));
        };
        // The window may show the uploads, which are busy here.
        cx.defer(move |cx| {
            let ways = (&["Replace", "Keep both"][..], false);
            let _ = asks_in.update(cx, |_, window, cx| Sure::which(title, words, ways, answer, window, cx));
        });
    }

    /// Leaves to the assistant what has arrived. A folder waits until everything is in it.
    fn hand_over(&mut self, cx: &mut Context<Self>) {
        let mut organized = self.items.iter().filter(|item| item.is_organized);
        if organized.clone().any(|item| matches!(item.state, State::Waiting | State::Sending)) {
            return;
        }
        let is_full = organized.all(|item| matches!(item.state, State::Done));
        let folders = if is_full { std::mem::take(&mut self.filling) } else { Vec::new() };
        let arrived = std::mem::take(&mut self.arrived);
        if arrived.is_empty() && folders.is_empty() {
            return;
        }
        Organizer::of(cx).update(cx, |organizer, cx| {
            organizer.add(arrived, cx);
            organizer.organize(folders, cx);
        });
    }

    /// Whether everything is with the assistant now, which has more to say about it.
    fn is_handed_over(&self) -> bool {
        self.items.iter().all(|item| item.is_organized && matches!(item.state, State::Done))
    }

    fn busy(&self) -> bool {
        self.items.iter().any(|item| matches!(item.state, State::Waiting | State::Sending))
    }

    fn done(&self) -> usize {
        self.items.iter().filter(|item| matches!(item.state, State::Done)).count()
    }

    /// Those that did not make it, and why.
    fn failed(&self) -> impl Iterator<Item = &SharedString> {
        self.items.iter().filter_map(|item| match &item.state {
            State::Failed(words) => Some(words),
            _ => None,
        })
    }

    /// How much of everything has arrived, as a part of 1.
    fn share(&self) -> f32 {
        let total: u64 = self.items.iter().map(|item| item.size).sum();
        let sent = |item: &Item| match item.state {
            State::Done => item.size,
            _ => item.sent.load(Ordering::Relaxed),
        };
        let sent: u64 = self.items.iter().map(sent).sum();
        if total == 0 { 0. } else { (sent as f32 / total as f32).min(1.) }
    }

    fn result(&self) -> String {
        match (self.failed().count(), self.items.len()) {
            (0, 1) => "Uploaded".into(),
            (0, all) => format!("Uploaded {all} files"),
            (1, _) => "1 file couldn't be uploaded".into(),
            (failed, _) => format!("{failed} files couldn't be uploaded"),
        }
    }

    /// Whether there is a card to show.
    pub fn has_card(&self) -> bool {
        self.looking || !self.items.is_empty()
    }

    /// Lets the rest of the app know, for people who do something else meanwhile.
    fn tell(&self, cx: &mut App) {
        // Somebody else may sit there by now.
        if !Account::is_in(cx) || cx.global::<Account>().me.user_id != self.user {
            return;
        }
        if !self.busy() {
            let words = self.failed().next().cloned().unwrap_or_default();
            let result = (!self.is_handed_over()).then(|| (self.result().into(), words));
            return done_doing(DOING, result, cx);
        }
        let (place, all) = (self.place, self.items.len());
        let doing = Doing {
            id: DOING,
            name: "Uploading files".into(),
            words: format!("{} of {all}", (self.done() + 1).min(all)).into(),
            share: Some(self.share()),
            place,
            open: Rc::new(move |cx| go_to(place, cx)),
        };
        now_doing(doing, cx);
    }

    fn send_more(&mut self, cx: &mut Context<Self>) {
        let sending = self.items.iter().filter(|item| matches!(item.state, State::Sending)).count();
        for _ in sending..AT_ONCE {
            let Some(item) = self.items.iter_mut().find(|item| matches!(item.state, State::Waiting)) else { return };
            item.state = State::Sending;
            let (id, path, goes, sent) = (item.id, item.path.clone(), item.goes, item.sent.clone());
            let same_name = item.same_name;
            let session = Account::session(cx);
            cx.ask(
                async move {
                    let progress = |progress: Progress| sent.store(progress.sent, Ordering::Relaxed);
                    goes.upload(&session, &path, same_name, progress).await
                },
                move |this, answer, cx| {
                    let state = match answer {
                        Ok(file) => {
                            this.arrived.extend((goes == Goes::Organized).then_some(file.id));
                            State::Done
                        }
                        Err(error) => State::Failed(failure(&error, cx)),
                    };
                    if let Some(item) = this.items.iter_mut().find(|item| item.id == id) {
                        item.state = state;
                    }
                    this.send_more(cx);
                    this.hand_over(cx);
                    cx.notify();
                },
            )
            .detach();
        }
    }

    /// Shows progress while there is some, and tidies up a moment after everything went well.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.watching, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let busy = this.update(cx, |this, cx| {
                    cx.notify();
                    this.tell(cx);
                    this.busy()
                });
                match busy {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(_) => return,
                }
            }
            let handed_over = this.update(cx, |this, _| {
                this.watching = false;
                this.is_handed_over()
            });
            // The card of the assistant takes the place of this one.
            if !handed_over.unwrap_or(true) {
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.items.iter().all(|item| matches!(item.state, State::Done)) {
                    this.items.clear();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        for item in self.items.iter_mut().filter(|item| matches!(item.state, State::Failed(_))) {
            item.state = State::Waiting;
        }
        self.send_more(cx);
        self.watch(cx);
        cx.notify();
    }
}

pub const PHOTOS: Offer = Offer(
    "Photos and videos",
    &[
        "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif", "dng", "mp4", "m4v", "mov",
        "mkv", "webm", "3gp", "avi", "jfif",
    ],
);

fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|ending| PHOTOS.1.iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

fn is_hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.starts_with('.') || name.eq_ignore_ascii_case("thumbs.db") || name.eq_ignore_ascii_case("desktop.ini")
    })
}

pub(crate) fn pictures_in(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(if is_picture(path) { vec![path.to_owned()] } else { Vec::new() });
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        // A link could lead in circles.
        if !entry.file_type()?.is_symlink() && !is_hidden(&entry.path()) {
            found.extend(pictures_in(&entry.path())?);
        }
    }
    found.sort();
    Ok(found)
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Goes on with the folder of that name if there is one, as every computer does.
async fn make_folder(session: &Session, name: String, at: Destination) -> std::io::Result<Destination> {
    let folder = NewFolder { space: at.space, parent: at.parent, name, keep_out_of_photos: false };
    let folder = session.folder_called(&folder).await.map_err(std::io::Error::other)?;
    Ok(Destination { parent: Some(folder.id), ..at })
}

/// Makes a folder for the assistant to organize as a whole, once everything is in it. Its id goes to `folders`.
pub(crate) async fn organized_in<T: From<Destination>>(
    session: &Session,
    path: PathBuf,
    found: &mut Vec<(PathBuf, T)>,
    folders: &mut Vec<Uuid>,
) -> std::io::Result<()> {
    let at = Destination { space: Audience::Private, parent: None };
    // One of the same name may be there already, and what is in that has its place.
    let there = session.folders().await.map_err(std::io::Error::other)?;
    let is_taken = |name: &str| {
        let mut there = there.iter().filter(|folder| folder.space == at.space && folder.parent.is_none());
        there.any(|folder| folder.name.eq_ignore_ascii_case(name))
    };
    let target = make_folder(session, free_name(&name_of(&path), true, is_taken), at).await?;
    folders.extend(target.parent);
    fill(session, path, target, found).await
}

/// What happens if there is a file of this name already, unless somebody says otherwise. Cameras use the same names again
/// and again, and everybody's photos are together outside of folders, so there it means nothing.
pub(crate) fn same_name(path: &Path, goes: Goes, is_for_photos: bool) -> SameName {
    match goes {
        Goes::Organized => SameName::Both,
        Goes::To(target) if is_for_photos || (target.parent.is_none() && is_picture(path)) => SameName::Both,
        Goes::To(_) => SameName::Number,
    }
}

/// The names of the files in the folders where something goes.
struct NamesThere {
    /// The folders that were there before, if that is known. The others are new, so nothing is in them.
    folders: Option<HashSet<Uuid>>,
    /// In lower case.
    names: HashMap<Destination, HashSet<String>>,
}

impl NamesThere {
    async fn before(session: &Session, paths: &[PathBuf]) -> Self {
        // Only a folder with folders in it makes new ones.
        let folders = match paths.iter().any(|path| path.is_dir()) {
            true => session.folders().await.ok().map(|all| all.into_iter().map(|folder| folder.id).collect()),
            false => None,
        };
        Self { folders, names: HashMap::new() }
    }

    async fn have(&mut self, session: &Session, path: &Path, goes: Goes) -> bool {
        let Goes::To(at) = goes else { return false };
        let is_new = |folder: Uuid| self.folders.as_ref().is_some_and(|before| !before.contains(&folder));
        if at.parent.is_some_and(is_new) {
            return false;
        }
        if !self.names.contains_key(&at) {
            // Without an answer nobody is asked, and nothing is replaced.
            let there = everything_in(session, at).await.unwrap_or_default();
            let names =
                there.into_iter().filter(|file| file.kind != FileKind::Folder).map(|file| file.name.to_lowercase());
            self.names.insert(at, names.collect());
        }
        self.names[&at].contains(&name_of(path).to_lowercase())
    }
}

fn entries_of(folder: &Path) -> std::io::Result<Vec<(PathBuf, FileType)>> {
    let entries =
        std::fs::read_dir(folder)?.map(|entry| entry.and_then(|entry| Ok((entry.path(), entry.file_type()?))));
    entries.collect()
}

/// Makes the same folders on the hub, and lists the files that go into them.
pub(crate) async fn all_in<T: From<Destination>>(
    session: &Session,
    path: PathBuf,
    target: Destination,
    found: &mut Vec<(PathBuf, T)>,
) -> std::io::Result<()> {
    if !path.is_dir() {
        found.push((path, target.into()));
        return Ok(());
    }
    let target = make_folder(session, name_of(&path), target).await?;
    fill(session, path, target, found).await
}

/// Lists what goes into a folder that is on the hub, and makes the folders in it.
async fn fill<T: From<Destination>>(
    session: &Session,
    path: PathBuf,
    target: Destination,
    found: &mut Vec<(PathBuf, T)>,
) -> std::io::Result<()> {
    let mut folders = vec![(path, target)];
    while let Some((path, target)) = folders.pop() {
        for (path, kind) in hub_tasks::spawn_blocking(move || entries_of(&path)).await?? {
            if is_hidden(&path) {
                continue;
            }
            if kind.is_dir() {
                let inner = make_folder(session, name_of(&path), target).await?;
                folders.push((path, inner));
            } else if kind.is_file() {
                found.push((path, target.into()));
            }
        }
    }
    Ok(())
}

impl Render for Uploads {
    /// What is going on, in the corner of the page.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let corner = div().absolute().right(px(28.)).bottom(px(28.)).flex().flex_col().items_end().gap(px(12.));
        let corner = corner.child(Organizer::of(cx));
        if !self.has_card() {
            return corner;
        }
        let failed = self.failed().next().cloned();
        let share = follow("uploads-share", self.share(), PROGRESS, window, cx);
        let busy = self.busy() || self.looking;
        let all = self.items.len();
        let title = match busy {
            true if all == 0 => "Looking for files".to_owned(),
            true => format!("Uploading {} of {all}", (self.done() + 1).min(all)),
            false => self.result(),
        };
        let text = match &failed {
            Some(words) if !busy => words.clone(),
            _ => self
                .items
                .iter()
                .find(|item| matches!(item.state, State::Sending))
                .map(|item| item.name.clone())
                .unwrap_or_default(),
        };
        let radius = px(20.);
        let card = {
            div().id("uploads").occlude().relative().w(px(330.)).rounded(radius).child(glass(radius)).child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .p(px(16.))
                    .child(match (busy, failed.is_none()) {
                        (true, _) => progress_ring("uploading", px(24.), cx).into_any_element(),
                        (_, true) => Icon::Success.size(px(24.)).text_color(c.text_secondary).into_any_element(),
                        _ => Icon::Warning.size(px(24.)).text_color(c.critical).into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_strong(&style).child(title))
                            .when(!text.is_empty(), |this| {
                                this.child(div().text_caption(&style).when(busy, |this| this.truncate()).child(text))
                            })
                            .when(busy, |this| {
                                this.child(
                                    div()
                                        .mt(px(10.))
                                        .h(px(4.))
                                        .rounded_full()
                                        .bg(c.divider)
                                        .child(div().h_full().w(relative(share)).rounded_full().bg(c.accent)),
                                )
                            }),
                    )
                    .when(!busy && failed.is_some(), |this| {
                        this.child(
                            Button::icon_only("uploads-retry", Icon::Refresh, "Try again")
                                .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                        )
                        .child(
                            Button::icon_only("uploads-close", Icon::Close, "Close").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.items.clear();
                                    // What did arrive is still to be organized.
                                    this.hand_over(cx);
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
        };
        corner.child(card.alerts("uploads-come"))
    }
}

/// Asks which files of this computer a group should get, or whoever else will see them.
pub fn ask_and_upload_for(space: Audience, window: &mut Window, cx: &mut App) {
    pick::ask_for(Uploads::of(cx), Destination { space, parent: None }, pick::Wanted::Files, window, cx);
}

/// Lets people drop files on the page of a group.
pub fn drop_for(page: Stateful<Div>, space: Audience, cx: &mut App) -> Stateful<Div> {
    let uploads = Uploads::of(cx);
    drop_zone(page, &uploads, Some(Destination { space, parent: None }.into()), false, cx)
}

/// Lets people drop files on a page. Without a place to put them, they choose one by where they drop them.
pub fn drop_zone(
    page: Stateful<Div>,
    uploads: &Entity<Uploads>,
    goes: Option<Goes>,
    pictures: bool,
    cx: &mut App,
) -> Stateful<Div> {
    let lands: Vec<Stateful<Div>> = match goes {
        Some(goes) => vec![land(uploads, goes, pictures, cx)],
        None => {
            let to = |space| Goes::To(Destination { space, parent: None });
            let organized = Organizer::of(cx).read(cx).is_there().then_some(Goes::Organized);
            let all = organized.into_iter().chain([to(Audience::Home), to(Audience::Private)]);
            all.map(|goes| land(uploads, goes, pictures, cx)).collect()
        }
    };
    page.child(only_while_dragging().p(px(28.)).flex().gap(px(20.)).children(lands))
}

/// Something above a page that is only there while files of this computer are dragged over that.
pub fn only_while_dragging() -> Div {
    // The style of a group would not do: an element without anything of its own to watch never gets it.
    div().absolute().inset_0().invisible().drag_over::<ExternalPaths>(|this, _, _, _| this.visible())
}

/// Where files can be dropped, with what happens to them there.
fn land(uploads: &Entity<Uploads>, goes: Goes, pictures: bool, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let (icon, title, text): (Icon, SharedString, &str) = match goes {
        Goes::Organized => {
            (Icon::Assistant, "Organize automatically".into(), "They stay private until you share them.")
        }
        Goes::To(Destination { space: space @ Audience::Circle(_), parent: None }) => {
            let title = format!("Drop to share with {}", seen_by(space, cx));
            (seen_by_icon(space), title.into(), "Everyone in the group can see the files.")
        }
        Goes::To(Destination { space: Audience::Home, parent: None }) => {
            (Icon::People, "Everyone at home".into(), "Anyone at home can see them.")
        }
        Goes::To(Destination { space: Audience::Private, parent: None }) => {
            (Icon::Lock, "Private".into(), "Nobody else can see them, not even administrators.")
        }
        Goes::To(_) => (Icon::Upload, "Drop to upload".into(), "Files are added to this folder."),
    };
    let radius = px(28.);
    div().id(title.clone()).relative().flex_1().rounded(radius).child(glass(radius)).child(
        takes_drops(uploads, goes, pictures, cx)
            .relative()
            .size_full()
            .rounded(radius)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(icon.size(px(40.)).text_color(c.accent_text))
            .child(div().text_title(&style).child(title))
            .child(div().text_body(&style).text_color(c.text_secondary).text_center().child(text)),
    )
}

/// Lights up when files are over it, and uploads what is dropped on it.
pub fn takes_drops(uploads: &Entity<Uploads>, goes: Goes, pictures: bool, cx: &App) -> Stateful<Div> {
    let (uploads, c) = (uploads.clone(), cx.style().colors.clone());
    let (glow, line) = (c.selected, c.selected_border);
    div()
        .id("inside")
        .border_2()
        .border_color(Hsla { a: 0., ..line })
        .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).border_color(line))
        .on_drop(move |paths: &ExternalPaths, window, cx| {
            let (paths, uploads, asks_in) = (paths.paths().to_vec(), uploads.clone(), window.window_handle());
            let add = Rc::new(move |goes: Goes, cx: &mut App| {
                uploads.update(cx, |uploads, cx| uploads.add(paths.clone(), goes, pictures, asks_in, cx));
            });
            if goes != Goes::Organized {
                return add(goes, cx);
            }
            let private = Destination { space: Audience::Private, parent: None };
            let or = add.clone();
            let then = move |_: &mut Window, cx: &mut App| add(Goes::Organized, cx);
            Organizer::when_allowed(then, move |_, cx| or(private.into(), cx), window, cx);
        })
}
