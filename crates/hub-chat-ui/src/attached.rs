//! What goes along with a message to the AI: pictures, which are in the message itself, and every other kind of file,
//! which goes to the person's private files and is only named in the message.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use gpui_kit::{Image, ImageFormat, SharedString};
use hub_app::for_a_moment;
use hub_client::{Error, Session, protocol::ai::Content};
use jiff::ZonedDateTime;
use uuid::Uuid;

/// What the largest models accept. Larger pictures go along as files.
const LARGEST_PICTURE: u64 = 5_000_000;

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

/// Whether models can look at it as it is.
pub fn is_picture(name: &str, size: u64) -> bool {
    format_of(Path::new(name)).is_some() && size <= LARGEST_PICTURE
}

/// What kind of picture it is, if models can look at that kind.
pub fn format_of(path: &Path) -> Option<ImageFormat> {
    match path.extension()?.to_str()?.to_lowercase().as_str() {
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "png" => Some(ImageFormat::Png),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// Reads files from this computer. Takes a moment.
pub fn read(paths: Vec<PathBuf>) -> Vec<Found> {
    let files = paths.into_iter().filter(|path| path.is_file());
    let found = files.map(|path| {
        let name = path.to_string_lossy();
        let size = std::fs::metadata(&path).map_or(u64::MAX, |about| about.len());
        let picture = format_of(&path).filter(|_| is_picture(&name, size));
        match picture.and_then(|format| Some((format, std::fs::read(&path).ok()?))) {
            Some((format, bytes)) => Found::Picture(Arc::new(Image::from_bytes(format, bytes))),
            None => Found::File(path),
        }
    });
    found.collect()
}

/// A picture that somebody copied. If models cannot look at it as it is, it becomes a file.
pub fn pasted(image: &Image) -> Option<Found> {
    let ending = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        _ => return None,
    };
    let name = format!("Pasted {}.{ending}", ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S"));
    if is_picture(&name, image.bytes.len() as u64) {
        return Some(Found::Picture(Arc::new(image.clone())));
    }
    let folder = for_a_moment().join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&folder).ok()?;
    let path = folder.join(name);
    std::fs::write(&path, &image.bytes).ok()?;
    Some(Found::File(path))
}

/// Brings one to the hub, to where the originals of letters are.
pub async fn upload(session: Session, path: PathBuf) -> Result<Uuid, Error> {
    let place = session.papers_place().await?;
    Ok(session.upload(&path, place.space, place.parent, |_| {}).await?.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_go_into_the_message_and_everything_else_is_a_file() {
        let folder = std::env::temp_dir().join(format!("homehub-attached-{}", Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("a folder.png")).unwrap();
        let path = |name: &str| folder.join(name);
        std::fs::write(path("note.JPG"), b"picture").unwrap();
        std::fs::write(path("invoice.pdf"), b"%PDF").unwrap();
        std::fs::write(path("huge.png"), vec![0; LARGEST_PICTURE as usize + 1]).unwrap();
        let names = ["note.JPG", "invoice.pdf", "huge.png", "a folder.png", "gone.pdf"];
        let found = read(names.iter().map(|name| path(name)).collect());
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
