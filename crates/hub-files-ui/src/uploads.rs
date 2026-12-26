//! Files on their way to the hub. They keep going whatever page is open.

use std::{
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
    App, Context, Div, Entity, ExternalPaths, Global, Hsla, SharedString, Stateful, Window, div, px, relative,
};
use hub_app::{Account, Doing, Offer, done_doing, failure, go_to, now_doing, online, seen_by, seen_by_icon};
use hub_client::{
    Session,
    protocol::{Audience, Destination, NewFolder},
};
use hub_ui::{
    ActiveStyle, Button, Icon, StyledText, glass,
    motion::{Appears, PROGRESS, follow},
    progress_ring,
};
use uuid::Uuid;

use crate::{files::FILES, photos, pick};

/// For [`now_doing`].
const DOING: &str = "uploads";

/// At the same time. Two keep the line busy while the hub thinks about one of them.
const AT_ONCE: usize = 2;

struct Item {
    id: usize,
    name: SharedString,
    path: PathBuf,
    target: Destination,
    size: u64,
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
}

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
        let uploads =
            cx.new(|_| Self { user, items: Vec::new(), last_id: 0, looking: false, watching: false, place: FILES.id });
        cx.set_global(Shared(uploads.clone()));
        uploads
    }

    /// Uploads files, and folders with everything in them. `pictures` leaves out everything else.
    pub fn add(&mut self, paths: Vec<PathBuf>, target: Destination, pictures: bool, cx: &mut Context<Self>) {
        self.looking = true;
        self.place = if pictures { photos::PHOTOS.id } else { FILES.id };
        let session = Account::session(cx);
        let found = online(cx, async move {
            let mut found = Vec::new();
            for path in paths {
                let result = if pictures {
                    hub_tasks::spawn_blocking(move || pictures_in(&path))
                        .await
                        .unwrap_or_else(|crashed| Err(crashed.into()))
                        .map(|paths| {
                            found.extend(paths.into_iter().map(|path| (path, target)));
                        })
                } else {
                    all_in(&session, path, target, &mut found).await
                };
                if let Err(error) = result {
                    tracing::warn!(%error, "a folder could not be read completely");
                }
            }
            let mut sized = Vec::new();
            for (path, target) in found {
                let size = hub_disk::size(&path).await.unwrap_or_default();
                sized.push((path, target, size));
            }
            sized
        });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.looking = false;
                // What went well before is no longer interesting.
                if !this.busy() {
                    this.items.clear();
                }
                for (path, target, size) in found {
                    this.last_id += 1;
                    this.items.push(Item {
                        id: this.last_id,
                        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned().into(),
                        path,
                        target,
                        size,
                        sent: Arc::default(),
                        state: State::Waiting,
                    });
                }
                this.send_more(cx);
                this.watch(cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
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

    /// Lets the rest of the app know, for people who do something else meanwhile.
    fn tell(&self, cx: &mut App) {
        // Somebody else may sit there by now.
        if !Account::is_in(cx) || cx.global::<Account>().me.user_id != self.user {
            return;
        }
        if !self.busy() {
            let words = self.failed().next().cloned().unwrap_or_default();
            return done_doing(DOING, Some((self.result().into(), words)), cx);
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
            let (id, path, target, sent) = (item.id, item.path.clone(), item.target, item.sent.clone());
            let session = Account::session(cx);
            let answer = online(cx, async move {
                let progress = |progress: hub_client::Progress| sent.store(progress.sent, Ordering::Relaxed);
                session.upload(&path, target.space, target.parent, progress).await
            });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this, cx| {
                    let state = match answer {
                        Ok(_) => State::Done,
                        Err(error) => State::Failed(failure(&error, cx)),
                    };
                    if let Some(item) = this.items.iter_mut().find(|item| item.id == id) {
                        item.state = state;
                    }
                    this.send_more(cx);
                    cx.notify();
                })
            })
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
            let _ = this.update(cx, |this, _| this.watching = false);
            cx.background_executor().timer(Duration::from_secs(3)).await;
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

fn entries_of(folder: &Path) -> std::io::Result<Vec<(PathBuf, FileType)>> {
    let entries = std::fs::read_dir(folder)?.map(|entry| entry.and_then(|entry| Ok((entry.path(), entry.file_type()?))));
    entries.collect()
}

/// Makes the same folders on the hub, and lists the files that go into them.
pub(crate) async fn all_in(
    session: &Session,
    path: PathBuf,
    target: Destination,
    found: &mut Vec<(PathBuf, Destination)>,
) -> std::io::Result<()> {
    if !path.is_dir() {
        found.push((path, target));
        return Ok(());
    }
    let mut folders = vec![(path, target)];
    while let Some((path, target)) = folders.pop() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let folder = NewFolder { space: target.space, parent: target.parent, name, keep_out_of_photos: false };
        let folder = session.create_folder(&folder).await.map_err(std::io::Error::other)?;
        let target = Destination { parent: Some(folder.id), ..target };
        for (path, kind) in hub_tasks::spawn_blocking(move || entries_of(&path)).await?? {
            if is_hidden(&path) {
                continue;
            }
            if kind.is_dir() {
                folders.push((path, target));
            } else if kind.is_file() {
                found.push((path, target));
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
        let there = self.looking || !self.items.is_empty();
        if !there {
            return div();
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
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
        };
        div().absolute().right(px(28.)).bottom(px(28.)).child(card.alerts("uploads-come"))
    }
}

/// Asks which files of this computer a group should get, or whoever else will see them.
pub fn ask_and_upload_for(space: Audience, window: &mut Window, cx: &mut App) {
    pick::ask_for(Uploads::of(cx), Destination { space, parent: None }, pick::Wanted::Files, window, cx);
}

/// Lets people drop files on the page of a group.
pub fn drop_for(page: Stateful<Div>, space: Audience, cx: &mut App) -> Stateful<Div> {
    let uploads = Uploads::of(cx);
    drop_zone(page, uploads, Some(Destination { space, parent: None }), false, cx)
}

/// Lets people drop files on a page. Without a folder to put them in, they choose who may see them by where they drop
/// them.
pub fn drop_zone(
    page: Stateful<Div>,
    uploads: Entity<Uploads>,
    folder: Option<Destination>,
    pictures: bool,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let half = |target: Destination, icon: Icon, title: SharedString, text: &'static str| {
        let uploads = uploads.clone();
        let (glow, line) = (c.selected, c.selected_border);
        div().id(title.clone()).relative().flex_1().rounded(px(28.)).child(glass(px(28.))).child(
            div()
                .id("inside")
                .relative()
                .size_full()
                .rounded(px(28.))
                .border_2()
                .border_color(Hsla { a: 0., ..line })
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).border_color(line))
                .on_drop(move |paths: &ExternalPaths, _, cx| {
                    let paths = paths.paths().to_vec();
                    uploads.update(cx, |uploads, cx| uploads.add(paths, target, pictures, cx));
                })
                .child(icon.size(px(40.)).text_color(c.accent_text))
                .child(div().text_title(&style).child(title))
                .child(div().text_body(&style).text_color(c.text_secondary).child(text)),
        )
    };
    let halves = match folder {
        Some(target @ Destination { space: Audience::Circle(_), parent: None }) => {
            let title = format!("Drop to share with {}", seen_by(target.space, cx));
            vec![half(target, seen_by_icon(target.space), title.into(), "Everyone in the group can see the files.")]
        }
        Some(target) => vec![half(target, Icon::Upload, "Drop to upload".into(), "Files are added to this folder.")],
        None => vec![
            half(
                Destination { space: Audience::Home, parent: None },
                Icon::People,
                "Everyone at home".into(),
                "Anyone at home can see them.",
            ),
            half(
                Destination { space: Audience::Private, parent: None },
                Icon::Lock,
                "Private".into(),
                "Nobody else can see them, not even administrators.",
            ),
        ],
    };
    page.child(
        div()
            .absolute()
            .inset_0()
            .p(px(28.))
            .flex()
            .gap(px(20.))
            .invisible()
            // The style of a group would not do: an element without anything of its own to watch never gets it.
            .drag_over::<ExternalPaths>(|this, _, _, _| this.visible())
            .children(halves),
    )
}
