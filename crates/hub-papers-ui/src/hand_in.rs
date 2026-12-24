//! Letters on their way to the hub. They keep going whatever page is open.

use std::path::PathBuf;

use gpui_kit::{App, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, ImageFormat, SharedString};
use hub_app::{Account, failure, keep, online};
use hub_client::{Error, Session, protocol::papers::Paper};
use jiff::ZonedDateTime;
use uuid::Uuid;

/// One letter as somebody brought it.
pub enum Brought {
    /// Photos of its pages, or one document.
    Files(Vec<PathBuf>),
    /// From the clipboard.
    Copied { name: String, bytes: Vec<u8> },
    /// Files that are on the hub already.
    Known(Vec<Uuid>),
}

/// The hub has it now, and begins to read.
pub struct HandedIn(pub Paper);

#[derive(Default)]
pub struct HandingIn {
    pub on_the_way: usize,
    pub trouble: Option<SharedString>,
}

impl EventEmitter<HandedIn> for HandingIn {}

impl HandingIn {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self::default())
    }

    /// Photos that come together are the pages of one letter. Every other file is a letter of its own.
    pub fn bring_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let is_picture = |path: &PathBuf| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            hub_media::kind("", &name).1.starts_with("image/")
        };
        let (pages, others): (Vec<_>, Vec<_>) = paths.into_iter().filter(|path| path.is_file()).partition(is_picture);
        if !pages.is_empty() {
            self.bring(Brought::Files(pages), cx);
        }
        for path in others {
            self.bring(Brought::Files(vec![path]), cx);
        }
    }

    /// Whatever somebody copied: files, a picture, or the text of an email. Says whether there was anything.
    pub fn paste(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        let now = ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S").to_string();
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => self.bring_files(paths.paths().to_vec(), cx),
                ClipboardEntry::Image(image) => {
                    let ending = match image.format {
                        ImageFormat::Jpeg => "jpg",
                        ImageFormat::Webp => "webp",
                        ImageFormat::Gif => "gif",
                        ImageFormat::Bmp => "bmp",
                        ImageFormat::Tiff => "tiff",
                        _ => "png",
                    };
                    self.bring(
                        Brought::Copied { name: format!("Pasted {now}.{ending}"), bytes: image.bytes.clone() },
                        cx,
                    );
                }
                ClipboardEntry::String(text) if !text.text().trim().is_empty() => {
                    let bytes = text.text().clone().into_bytes();
                    self.bring(Brought::Copied { name: format!("Pasted {now}.txt"), bytes }, cx);
                }
                _ => continue,
            }
            // The other entries are the same in another form.
            return;
        }
    }

    pub fn bring(&mut self, brought: Brought, cx: &mut Context<Self>) {
        self.on_the_way += 1;
        self.trouble = None;
        let answer = online(cx, send(Account::session(cx), brought));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.on_the_way -= 1;
                match answer {
                    Ok(paper) => cx.emit(HandedIn(paper)),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

async fn send(session: Session, brought: Brought) -> Result<Paper, Error> {
    let paths = match brought {
        Brought::Known(files) => return session.hand_in(&files).await,
        Brought::Files(paths) => paths,
        Brought::Copied { name, bytes } => {
            let folder = std::env::temp_dir().join(format!("homehub-letter-{}", Uuid::new_v4()));
            let path = folder.join(name);
            let sent = async {
                let mut private = tokio::fs::DirBuilder::new();
                #[cfg(unix)]
                private.mode(0o700);
                private.create(&folder).await?;
                tokio::fs::write(&path, bytes).await?;
                send_files(&session, &[path]).await
            };
            let sent = sent.await;
            let _ = tokio::fs::remove_dir_all(&folder).await;
            return sent;
        }
    };
    send_files(&session, &paths).await
}

async fn send_files(session: &Session, paths: &[PathBuf]) -> Result<Paper, Error> {
    let place = session.papers_place().await?;
    let mut files = Vec::new();
    for path in paths {
        files.push(session.upload(path, place.space, place.parent, |_| {}).await?.id);
    }
    session.hand_in(&files).await
}
