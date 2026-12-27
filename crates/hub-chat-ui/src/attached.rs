//! What goes along with a message to the AI: pictures, which are in the message itself, and every other kind of file,
//! which goes to the person's private files and is only named in the message.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use gpui_kit::{Image, ImageFormat, SharedString};
use hub_app::for_a_moment;
use hub_client::protocol::ai::Content;
use hub_views::conversation::begin::{is_picture, picture_type};
use jiff::ZonedDateTime;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum Attached {
    Picture(Arc<Image>),
    File(AttachedFile),
}

#[derive(Debug, Clone)]
pub struct AttachedFile {
    /// To find it again while it is on its way to the hub.
    pub key: Uuid,
    pub name: SharedString,
    /// What the hub calls it, once it is there.
    pub id: Option<Uuid>,
    /// It was among the files of the hub before, so taking it out of the message changes nothing else.
    pub was_there: bool,
}

/// What somebody dropped, picked or pasted.
pub enum Found {
    Picture(Arc<Image>),
    File(PathBuf),
}

impl AttachedFile {
    pub fn on_its_way(path: &Path) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Self { key: Uuid::new_v4(), name: name.into(), id: None, was_there: false }
    }

    pub fn known(id: Uuid, name: String) -> Self {
        Self { key: Uuid::new_v4(), name: name.into(), id: Some(id), was_there: true }
    }
}

impl Attached {
    pub fn is_ready(&self) -> bool {
        match self {
            Self::Picture(_) => true,
            Self::File(file) => file.id.is_some(),
        }
    }

    /// What was in a message that did not get to the hub.
    pub fn again(content: Content) -> Option<Self> {
        match content {
            Content::Text { .. } => None,
            Content::Image { media_type, data } => {
                let format = ImageFormat::from_mime_type(&media_type)?;
                Some(Self::Picture(Arc::new(Image::from_bytes(format, STANDARD.decode(data).ok()?))))
            }
            Content::File { id, name } => Some(Self::File(AttachedFile::known(id, name))),
        }
    }

    /// A file that is on the hub only because of this message.
    pub fn new_file(&self) -> Option<Uuid> {
        match self {
            Self::File(file) if !file.was_there => file.id,
            Self::File(_) | Self::Picture(_) => None,
        }
    }

    /// Nothing for a file that the hub does not have yet.
    pub fn content(&self) -> Option<Content> {
        match self {
            Self::Picture(picture) => Some(Content::Image {
                media_type: picture.format.mime_type().into(),
                data: STANDARD.encode(&picture.bytes),
            }),
            Self::File(file) => Some(Content::File { id: file.id?, name: file.name.to_string() }),
        }
    }
}

/// What kind of picture it is, if models can look at that kind.
pub fn format_of(path: &Path) -> Option<ImageFormat> {
    ImageFormat::from_mime_type(picture_type(path.file_name()?.to_str()?)?)
}

/// Reads files from this computer. Folders are left out.
pub async fn read(paths: Vec<PathBuf>) -> Vec<Found> {
    let mut found = Vec::new();
    for path in paths {
        let Ok(size) = hub_disk::size(&path).await else { continue };
        let picture = format_of(&path).filter(|_| is_picture(&path.to_string_lossy(), size));
        let read = match picture {
            Some(format) => hub_disk::read(&path).await.ok().map(|bytes| Image::from_bytes(format, bytes)),
            None => None,
        };
        found.push(read.map_or(Found::File(path), |picture| Found::Picture(Arc::new(picture))));
    }
    found
}

/// What a picture that somebody copied is called from now on. Nothing if it can't go along.
pub fn name_of_pasted(image: &Image) -> Option<String> {
    let ending = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        _ => return None,
    };
    Some(format!("Pasted {}.{ending}", ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S")))
}

/// If models cannot look at it as it is, it becomes a file.
pub async fn pasted(name: String, image: Image) -> io::Result<Found> {
    if is_picture(&name, image.bytes.len() as u64) {
        return Ok(Found::Picture(Arc::new(image)));
    }
    let folder = for_a_moment().join(Uuid::new_v4().to_string());
    hub_disk::create_dir_all(&folder).await?;
    let path = folder.join(name);
    hub_disk::write(&path, &image.bytes).await?;
    Ok(Found::File(path))
}

#[cfg(test)]
mod tests {
    use hub_views::conversation::begin::LARGEST_PICTURE;

    use super::*;

    #[tokio::test]
    async fn pictures_go_into_the_message_and_everything_else_is_a_file() {
        let folder = std::env::temp_dir().join(format!("homehub-attached-{}", Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("a folder.png")).unwrap();
        let path = |name: &str| folder.join(name);
        std::fs::write(path("note.JPG"), b"picture").unwrap();
        std::fs::write(path("invoice.pdf"), b"%PDF").unwrap();
        std::fs::write(path("huge.png"), vec![0; LARGEST_PICTURE as usize + 1]).unwrap();
        let names = ["note.JPG", "invoice.pdf", "huge.png", "a folder.png", "gone.pdf"];
        let found = read(names.iter().map(|name| path(name)).collect()).await;
        std::fs::remove_dir_all(&folder).unwrap();
        let found: Vec<_> = found.iter().map(|found| matches!(found, Found::Picture(_))).collect();
        assert_eq!(found, [true, false, false]);
    }

    #[test]
    fn a_file_is_only_in_the_message_once_the_hub_has_it() {
        let mut file = AttachedFile::on_its_way(Path::new("/somewhere/Letter.eml"));
        assert!(Attached::File(file.clone()).content().is_none());
        let id = Uuid::new_v4();
        file.id = Some(id);
        assert_eq!(Attached::File(file).content(), Some(Content::File { id, name: "Letter.eml".into() }));
    }
}
