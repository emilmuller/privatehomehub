//! Photos that go into something new, such as a post.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use gpui_kit::{App, Entity, RenderImage, Task};
use hub_app::{Account, online, words};
use hub_client::{
    Error, Session, Source,
    protocol::{Audience, File, PreviewSize, WallPhoto},
};
use image::imageops::FilterType;
use uuid::Uuid;

use crate::{
    pictures::{Pictures, for_screen},
    uploads::pictures_in,
};

/// As large as a photo gets in the app outside of a window of its own.
const LARGE: u32 = 1400;

/// A photo or a video, on the hub already or still on this computer. The hub gets those from here only when the thing
/// they are for is sent, so nobody sees what somebody only tried.
#[derive(Clone)]
pub enum Shot {
    Hub(WallPhoto),
    Here(Arc<Here>),
}

pub struct Here {
    /// Only for telling them apart.
    pub id: Uuid,
    pub source: Source,
    pub size: u64,
    /// What it looks like, if this computer can tell.
    pub picture: Option<Arc<RenderImage>>,
    shape: (u32, u32),
    pub is_video: bool,
    seconds: Option<f32>,
}

impl Shot {
    pub fn id(&self) -> Uuid {
        match self {
            Self::Hub(photo) => photo.id,
            Self::Here(here) => here.id,
        }
    }

    /// Only whoever is signed in sees it so far.
    pub fn is_private(&self) -> bool {
        matches!(self, Self::Hub(photo) if photo.space == Audience::Private)
    }

    pub fn is_video(&self) -> bool {
        match self {
            Self::Hub(photo) => photo.video,
            Self::Here(here) => here.is_video,
        }
    }

    pub(crate) fn seconds(&self) -> Option<f32> {
        match self {
            Self::Hub(photo) => photo.seconds,
            Self::Here(here) => here.seconds,
        }
    }

    /// The width compared to the height.
    pub(crate) fn shape(&self) -> f32 {
        let (width, height) = match self {
            Self::Hub(photo) => (photo.width.unwrap_or(0), photo.height.unwrap_or(0)),
            Self::Here(here) => here.shape,
        };
        if width == 0 || height == 0 { 1. } else { width as f32 / height as f32 }
    }

    pub(crate) fn in_words(&self) -> String {
        let what = if self.is_video() { "Video" } else { "Photo" };
        match self {
            Self::Hub(photo) => format!("{what}, {}", words::ago(photo.taken_at)),
            Self::Here(here) => format!("{what}, {}", here.source.name()),
        }
    }

    /// Looks at files of this computer. Folders are looked through, and what is neither a photo nor a video is left out.
    pub fn from_here(sources: Vec<Source>, cx: &App) -> Task<Vec<Self>> {
        cx.background_executor().spawn(async move {
            let mut shots = Vec::new();
            for source in sources {
                let sources = match source {
                    Source::File(path) => {
                        pictures_in(&path).unwrap_or_default().into_iter().map(Source::File).collect()
                    }
                    source => vec![source],
                };
                shots.extend(sources.into_iter().filter_map(Here::look));
            }
            shots
        })
    }
}

impl Here {
    fn look(source: Source) -> Option<Shot> {
        let size = source.size().ok()?;
        let is_video = source.media().starts_with("video/");
        let (picture, seconds) = source.picture().ok().flatten().unzip();
        let shape = picture.as_ref().map_or((0, 0), |picture| (picture.width(), picture.height()));
        let picture = picture.map(|picture| {
            let is_larger = shape.0.max(shape.1) > LARGE;
            for_screen(
                if is_larger { picture.resize(LARGE, LARGE, FilterType::Triangle) } else { picture }.into_rgba8(),
            )
        });
        let seconds = seconds.flatten().map(|seconds| seconds as f32);
        Some(Shot::Here(Arc::new(Self { id: Uuid::now_v7(), source, size, picture, shape, is_video, seconds })))
    }
}

/// Brings a photo from this computer home, where everybody sees it. `sent` counts its bytes.
pub fn bring_home(here: &Arc<Here>, sent: Arc<AtomicU64>, cx: &mut App) -> Task<Result<WallPhoto, Error>> {
    let (session, source) = (Account::session(cx), here.source.clone());
    let answer = online(cx, async move {
        let count = |progress: hub_client::Progress| sent.store(progress.sent, Ordering::Relaxed);
        send(&session, source, count).await
    });
    let (picture, pictures): (_, Entity<Pictures>) = (here.picture.clone(), Pictures::of(cx));
    cx.spawn(async move |cx| {
        let photo = answer.await.and_then(|file| WallPhoto::of(&file).ok_or(Error::Protocol))?;
        // The hub needs a moment to make its own.
        if let Some(picture) = picture {
            pictures.update(cx, |pictures, cx| pictures.have(photo.id, PreviewSize::Small, picture, cx));
        }
        Ok(photo)
    })
}

async fn send(session: &Session, source: Source, count: impl FnMut(hub_client::Progress)) -> Result<File, Error> {
    match source {
        Source::File(path) => session.upload(&path, Audience::Home, None, count).await,
        Source::Memory { name, content } => {
            let folder: PathBuf = std::env::temp_dir().join("PrivateHomeHub").join(Uuid::now_v7().to_string());
            tokio::fs::create_dir_all(&folder).await?;
            let path = folder.join(name);
            tokio::fs::write(&path, content).await?;
            let answer = session.upload(&path, Audience::Home, None, count).await;
            let _ = tokio::fs::remove_dir_all(&folder).await;
            answer
        }
    }
}
