//! Files on their way to the hub. They keep going whatever page is open.

use std::{
    path::{Path, PathBuf},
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
use hub_app::{Account, failure, online};
use hub_client::{
    Session,
    protocol::{NewFolder, Space},
};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, glass, progress_ring};
use uuid::Uuid;

use crate::motion::spring;

/// At the same time. Two keep the line busy while the hub thinks about one of them.
const AT_ONCE: usize = 2;

/// Where files go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub space: Space,
    pub folder: Option<Uuid>,
}

struct Item {
    id: usize,
    name: SharedString,
    path: PathBuf,
    target: Target,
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
    /// Something arrived since the last time somebody asked.
    news: bool,
    /// Folders are being read.
    looking: bool,
    watching: bool,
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
            cx.new(|_| Self { user, items: Vec::new(), last_id: 0, news: false, looking: false, watching: false });
        cx.set_global(Shared(uploads.clone()));
        uploads
    }

    pub fn take_news(&mut self) -> bool {
        std::mem::take(&mut self.news)
    }

    /// Uploads files, and folders with everything in them. `pictures` leaves out everything else.
    pub fn add(&mut self, paths: Vec<PathBuf>, target: Target, pictures: bool, cx: &mut Context<Self>) {
        self.looking = true;
        let session = Account::session(cx);
        let found = online(cx, async move {
            let mut found = Vec::new();
            for path in paths {
                let result = if pictures {
                    tokio::task::spawn_blocking(move || pictures_in(&path))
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
                let size = tokio::fs::metadata(&path).await.map_or(0, |meta| meta.len());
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

    fn send_more(&mut self, cx: &mut Context<Self>) {
        let sending = self.items.iter().filter(|item| matches!(item.state, State::Sending)).count();
        for _ in sending..AT_ONCE {
            let Some(item) = self.items.iter_mut().find(|item| matches!(item.state, State::Waiting)) else { return };
            item.state = State::Sending;
            let (id, path, target, sent) = (item.id, item.path.clone(), item.target, item.sent.clone());
            let session = Account::session(cx);
            let answer = online(cx, async move {
                let progress = |progress: hub_client::Progress| sent.store(progress.sent, Ordering::Relaxed);
                session.upload(&path, target.space, target.folder, progress).await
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
                    this.news = true;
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

const PICTURES: [&str; 20] = [
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif", "dng", "mp4", "m4v", "mov",
    "mkv", "webm", "3gp", "avi", "jfif",
];

fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|ending| PICTURES.iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

fn is_hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.starts_with('.') || name.eq_ignore_ascii_case("thumbs.db") || name.eq_ignore_ascii_case("desktop.ini")
    })
}

fn pictures_in(path: &Path) -> std::io::Result<Vec<PathBuf>> {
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

/// Makes the same folders on the hub, and lists the files that go into them.
async fn all_in(
    session: &Session,
    path: PathBuf,
    target: Target,
    found: &mut Vec<(PathBuf, Target)>,
) -> std::io::Result<()> {
    if !path.is_dir() {
        found.push((path, target));
        return Ok(());
    }
    let mut folders = vec![(path, target)];
    while let Some((path, target)) = folders.pop() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let folder = NewFolder { space: target.space, parent: target.folder, name };
        let folder = session.create_folder(&folder).await.map_err(std::io::Error::other)?;
        let target = Target { folder: Some(folder.id), ..target };
        let mut entries = tokio::fs::read_dir(&path).await?;
        while let Some(entry) = entries.next_entry().await? {
            let kind = entry.file_type().await?;
            if is_hidden(&entry.path()) {
                continue;
            }
            if kind.is_dir() {
                folders.push((entry.path(), target));
            } else if kind.is_file() {
                found.push((entry.path(), target));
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
        let up = spring("uploads", f32::from(there), window, cx);
        if up < 0.01 {
            return div();
        }
        let done = self.items.iter().filter(|item| matches!(item.state, State::Done)).count();
        let failed: Vec<&Item> = self.items.iter().filter(|item| matches!(item.state, State::Failed(_))).collect();
        let total: u64 = self.items.iter().map(|item| item.size).sum();
        let sent: u64 = self
            .items
            .iter()
            .map(|item| if matches!(item.state, State::Done) { item.size } else { item.sent.load(Ordering::Relaxed) })
            .sum();
        let share = if total == 0 { 0. } else { sent as f32 / total as f32 };
        let share = spring("uploads-share", share.min(1.), window, cx);
        let busy = self.busy() || self.looking;
        let all = self.items.len();
        let title = match (busy, failed.len()) {
            (true, _) if all == 0 => "Looking for files".to_owned(),
            (true, _) => format!("Bringing home {} of {all}", (done + 1).min(all)),
            (false, 0) if all == 1 => "Safe at home".to_owned(),
            (false, 0) => format!("All {all} are safe at home"),
            (false, 1) => "One file did not make it".to_owned(),
            (false, n) => format!("{n} files did not make it"),
        };
        let text = match failed.first() {
            Some(Item { state: State::Failed(words), .. }) if !busy => words.clone(),
            _ => self
                .items
                .iter()
                .find(|item| matches!(item.state, State::Sending))
                .map(|item| item.name.clone())
                .unwrap_or_default(),
        };
        let radius = px(20.);
        div().absolute().right(px(28.)).bottom(px(28. - 60. * (1. - up))).opacity(up).child(
            div().id("uploads").occlude().relative().w(px(330.)).rounded(radius).child(glass(radius)).child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .p(px(16.))
                    .child(match (busy, failed.is_empty()) {
                        (true, _) => progress_ring("uploading", px(24.), cx).into_any_element(),
                        (_, true) => Icon::Success.size(px(24.)).text_color(c.success).into_any_element(),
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
                    .when(!busy && !failed.is_empty(), |this| {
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
            ),
        )
    }
}

/// Lets people drop files on a page. Without a folder to put them in, they choose who may see them by where they drop
/// them.
pub fn drop_zone(
    page: Stateful<Div>,
    uploads: Entity<Uploads>,
    folder: Option<Target>,
    pictures: bool,
    cx: &App,
) -> Stateful<Div> {
    const GROUP: &str = "drop-zone";
    let style = cx.style();
    let c = &style.colors;
    let half = |target: Target, icon: Icon, title: SharedString, text: &'static str| {
        let uploads = uploads.clone();
        let (glow, line) = (c.glow, c.glow_border);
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
                .child(icon.size(px(44.)).text_color(c.accent_text))
                .child(div().text_title(&style).child(title))
                .child(div().text_body(&style).text_color(c.text_secondary).child(text)),
        )
    };
    let halves = match folder {
        Some(target) => vec![half(target, Icon::Upload, "Drop it here".into(), "It goes into the folder you are in.")],
        None => vec![
            half(
                Target { space: Space::Household, folder: None },
                Icon::People,
                "For everyone at home".into(),
                "All who live here can see it.",
            ),
            half(
                Target { space: Space::Private, folder: None },
                Icon::Lock,
                "Only for me".into(),
                "Nobody else can, not even whoever runs the hub.",
            ),
        ],
    };
    page.group(GROUP).child(
        div()
            .absolute()
            .inset_0()
            .p(px(28.))
            .flex()
            .gap(px(20.))
            .invisible()
            .group_drag_over::<ExternalPaths>(GROUP, |this| this.visible())
            .children(halves),
    )
}
