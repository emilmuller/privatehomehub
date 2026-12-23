//! The photos and videos this person may see.

use std::sync::Arc;

use hub_client::protocol::{PreviewSize, WallPhoto};

use crate::{Home, Result, Watch, home::id, kept, running::run};

const TOPICS: &[&str] = &["files"];

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Photo {
    pub id: String,
    /// Width divided by height.
    pub shape: f32,
    /// Milliseconds since 1970.
    pub taken_at: i64,
    pub is_video: bool,
    pub seconds: Option<f32>,
    /// A ThumbHash to show until the picture is there.
    pub glimpse: Option<Vec<u8>>,
}

impl From<WallPhoto> for Photo {
    fn from(photo: WallPhoto) -> Self {
        let shape = match (photo.width, photo.height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => width as f32 / height as f32,
            _ => 1.,
        };
        Self {
            id: photo.id.to_string(),
            shape,
            taken_at: photo.taken_at.as_millisecond(),
            is_video: photo.video,
            seconds: photo.seconds,
            glimpse: photo.glimpse.map(|glimpse| glimpse.0),
        }
    }
}

#[uniffi::export(with_foreign)]
pub trait PhotosWatcher: Send + Sync {
    /// All of them, the newest first.
    fn photos(&self, photos: Vec<Photo>);
}

#[uniffi::export]
impl Home {
    pub fn watch_photos(&self, watcher: Arc<dyn PhotosWatcher>) -> Arc<Watch> {
        let (session, mut changes, file) = (self.session.clone(), self.changes(), self.folder.join("photos.json"));
        Watch::over(async move {
            let show = |photos: Vec<WallPhoto>| watcher.photos(photos.into_iter().map(Photo::from).collect());
            if let Some(last) = kept::read(&file) {
                show(last);
            }
            loop {
                if let Ok(photos) = session.wall().await {
                    kept::write(&file, &photos);
                    show(photos);
                }
                if !changes.about(TOPICS).await {
                    return;
                }
            }
        })
    }

    /// A picture of the photo or video, 560 or 1600 pixels wide.
    pub async fn photo(&self, photo: String, large: bool) -> Result<Vec<u8>> {
        let session = self.session.clone();
        let size = if large { PreviewSize::Large } else { PreviewSize::Small };
        run(async move { Ok(session.preview(id(&photo)?, size).await?.into()) }).await
    }
}
