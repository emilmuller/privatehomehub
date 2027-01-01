//! Pictures in the text of a page. Each is a file of the page, and the text shows it the way Markdown does:
//! `![Our boiler](our-boiler-3f9c.jpg)`. Nobody has to know that. Whoever pastes a picture or drops one gets the line.

use std::{collections::HashMap, fs, path::PathBuf, sync::Arc};

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardEntry, ClipboardItem, Context, Div, Entity, ExternalPaths, Image, ImageFormat, ImageSource, SharedString,
    Window, div, img, px,
};
use hub_app::{Account, AskHub, DraggedFiles, failure};
use hub_client::{
    Error, Session,
    protocol::{
        Bytes, PreviewSize,
        wiki::{SaveWikiPage, SaveWithPictures, WikiFileCopy, WikiPage, pictures_in},
    },
};
use uuid::Uuid;

/// Enough to fill a page on any screen. A page is no place to keep the original.
const LARGEST: u32 = 2048;
/// What one is called that has no name, such as part of the screen.
const PICTURE: &str = "Picture";

/// Something that people write the text of a page with.
pub trait Writes: Sized + 'static {
    /// The text, as long as somebody writes, and the pictures that are new in it.
    fn writes(&mut self) -> Option<(Entity<TextareaState>, &mut Vec<WikiFileCopy>)>;
    fn has_trouble(&mut self, words: SharedString);
}

enum Source {
    File(PathBuf),
    Hub(Uuid),
    Memory(Vec<u8>),
}

impl Source {
    /// Its name without the ending, and what is in it.
    async fn read(self, session: &Session) -> Result<(String, Vec<u8>), Option<Error>> {
        match self {
            Self::Memory(content) => Ok((PICTURE.into(), content)),
            Self::Hub(id) => {
                let (file, content) = futures::join!(session.file(id), session.preview(id, PreviewSize::Large));
                let name = file.map_err(Some)?.name;
                let name = name.rsplit_once('.').map_or(&*name, |(name, _)| name).to_owned();
                Ok((name, content.map_err(Some)?.to_vec()))
            }
            Self::File(path) => {
                let name = path.file_stem().map_or_else(|| PICTURE.into(), |name| name.to_string_lossy().into_owned());
                let read = move || {
                    let is_small = fs::metadata(&path).is_ok_and(|about| about.len() <= hub_media::MAX_PICTURE);
                    is_small.then(|| fs::read(path).ok()).flatten()
                };
                let content = hub_tasks::spawn_blocking(read).await.expect("reading a file does not panic");
                Ok((name, content.ok_or(None)?))
            }
        }
    }
}

/// What the text of a page shows, and how.
fn for_page(content: &[u8]) -> Option<Vec<u8>> {
    let picture = hub_media::open(content).ok()?;
    let is_large = picture.width().max(picture.height()) > LARGEST;
    let picture = if is_large { picture.thumbnail(LARGEST, LARGEST) } else { picture };
    hub_media::jpeg(&hub_media::on_white(picture), 88).ok()
}

/// What a picture is called among the files of its page. It says what it is, and no other one ever has the same name, also
/// if somebody else adds one at this moment. Every program writes these letters the same way in an address.
fn path_for(name: &str) -> String {
    let words = name.split(|letter: char| !letter.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    let words: String = words.collect::<Vec<_>>().join("-").to_lowercase().chars().take(40).collect();
    let words = if words.is_empty() { PICTURE.to_lowercase() } else { words };
    let (number, _) = Uuid::new_v4().as_u64_pair();
    format!("{words}-{:04x}.jpg", number >> 48)
}

/// Puts a picture into the text that somebody is writing. Says whether there was one.
pub fn paste<V: Writes>(this: &mut V, item: &ClipboardItem, window: &mut Window, cx: &mut Context<V>) -> bool {
    let sources = item.entries().iter().flat_map(|entry| match entry {
        ClipboardEntry::Image(image) => vec![Source::Memory(image.bytes.clone())],
        ClipboardEntry::ExternalPaths(paths) => paths.paths().iter().cloned().map(Source::File).collect(),
        _ => Vec::new(),
    });
    let sources: Vec<_> = sources.collect();
    let is_found = !sources.is_empty();
    add(this, sources, window, cx);
    is_found
}

/// The same for files from this computer.
pub fn drop_files<V: Writes>(this: &mut V, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<V>) {
    add(this, paths.paths().iter().cloned().map(Source::File).collect(), window, cx);
}

/// The same for photos and files from the hub.
pub fn drop_from_hub<V: Writes>(this: &mut V, files: &DraggedFiles, window: &mut Window, cx: &mut Context<V>) {
    add(this, files.ids.iter().copied().map(Source::Hub).collect(), window, cx);
}

fn add<V: Writes>(this: &mut V, sources: Vec<Source>, window: &mut Window, cx: &mut Context<V>) {
    if sources.is_empty() || this.writes().is_none() {
        return;
    }
    let session = Account::session(cx);
    let read = async move {
        let mut pictures = Vec::with_capacity(sources.len());
        for source in sources {
            let (name, content) = source.read(&session).await?;
            let made = hub_tasks::spawn_blocking(move || for_page(&content)).await;
            pictures.push((name, made.expect("opening a picture does not panic").ok_or(None)?));
        }
        Ok(pictures)
    };
    cx.ask_in(window, read, |this, answer: Result<_, Option<Error>>, window, cx| {
        match answer {
            Ok(pictures) => pictures.into_iter().for_each(|(name, content)| put(this, &name, content, window, cx)),
            Err(Some(error)) => this.has_trouble(failure(&error, cx)),
            Err(None) => this.has_trouble("You can only add pictures, such as JPEG, PNG, WebP or HEIC files.".into()),
        }
        cx.notify();
    })
    .detach();
}

/// Writes the line that shows it where somebody is writing.
fn put<V: Writes>(this: &mut V, name: &str, content: Vec<u8>, window: &mut Window, cx: &mut Context<V>) {
    // Whoever has finished by now doesn't want it any more.
    let Some((text, pictures)) = this.writes() else { return };
    let path = path_for(name);
    pictures.push(WikiFileCopy { path: path.clone(), content: Bytes(content) });
    let words = name.replace(['[', ']', '\n'], " ");
    text.update(cx, |text, cx| {
        let value = text.value();
        let (before, after) = value.split_at(text.cursor().min(value.len()));
        let begins = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
        let ends = if after.starts_with('\n') { "" } else { "\n" };
        text.insert(format!("{begins}![{}]({path}){ends}", words.trim()), window, cx);
        text.focus(window, cx);
    });
}

/// A change of a page with those of these pictures that are still in its text.
pub fn with_pictures(page: SaveWikiPage, mut pictures: Vec<WikiFileCopy>) -> SaveWithPictures {
    pictures.retain(|picture| pictures_in(&page.text).any(|path| path == picture.path));
    SaveWithPictures { page, pictures }
}

/// The pictures of a page that are here, by how the text names them.
#[derive(Clone, Default)]
pub struct Shown(Arc<HashMap<String, Here>>);

#[derive(Clone)]
struct Here {
    image: Arc<Image>,
    wide: f32,
    high: f32,
}

/// The highest that one is in the text, so that nobody has to scroll past it.
const HIGHEST: f32 = 460.;

impl Shown {
    /// Those that are still to be brought.
    pub fn missing(&self, page: &WikiPage) -> Vec<String> {
        let all = page.files.iter().map(|file| &file.path);
        all.filter(|path| format_of(path).is_some() && !self.0.contains_key(*path)).cloned().collect()
    }

    pub fn add(&mut self, path: String, content: Vec<u8>) {
        if let Some(format) = format_of(&path)
            && let Some((wide, high)) = hub_media::measure(&content)
        {
            let image = Arc::new(Image::from_bytes(format, content));
            Arc::make_mut(&mut self.0).insert(path, Here { image, wide: wide as f32, high: high as f32 });
        }
    }

    pub fn get(&self, path: &str) -> Option<ImageSource> {
        self.0.get(path).map(|here| ImageSource::Image(here.image.clone()))
    }

    /// One that has a line to itself: never larger than it is, and as large as the page has room for.
    pub fn draw(&self, path: &str) -> Option<Div> {
        let Here { image, wide, high } = self.0.get(path)?;
        let ratio = wide / high;
        let picture = img(ImageSource::Image(image.clone())).size_full().rounded(px(10.));
        Some(div().w_full().max_w(px(wide.min(HIGHEST * ratio))).aspect_ratio(ratio).child(picture))
    }
}

/// What is in a file of a page, if it is a picture, such as `image/jpeg`.
pub fn kind_of(path: &str) -> Option<&'static str> {
    format_of(path).map(ImageFormat::mime_type)
}

fn format_of(path: &str) -> Option<ImageFormat> {
    let (_, ending) = path.rsplit_once('.')?;
    Some(match &*ending.to_lowercase() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::Audience;

    use super::*;
    use crate::editor::nothing;

    #[test]
    fn the_name_of_a_picture_says_what_it_is() {
        let path = path_for("Vår nye (kjele) [2]");
        assert!(path.starts_with("v-r-nye-kjele-2-") && path.ends_with(".jpg"), "{path}");
        assert!(path_for("…").starts_with("picture-"));
        assert_ne!(path_for("a"), path_for("a"));
    }

    #[test]
    fn only_what_the_text_shows_is_sent() {
        let picture = |path: &str| WikiFileCopy { path: path.into(), content: Bytes(Vec::new()) };
        let page = SaveWikiPage { text: "It is old\n![Boiler](boiler.jpg)".into(), ..nothing(Audience::Private) };
        let sent = with_pictures(page, vec![picture("boiler.jpg"), picture("other.jpg")]);
        assert_eq!(sent.pictures, [picture("boiler.jpg")]);
    }
}
