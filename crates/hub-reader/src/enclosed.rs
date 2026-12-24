//! Takes pictures and files out of documents, so that each can be found and looked at on its own.
//!
//! What the document says about a picture comes along: its description, its caption, and on which page it is. Lines,
//! bullets and other decoration stay behind.

use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, codecs::jpeg::JpegEncoder, metadata::Orientation,
};

use crate::{Kind, ReadError, book, mail, office, pdf, plain, web};

/// Goes up when this takes something better out, so that every document is looked at again.
pub const VERSION: i32 = 1;

/// Out of one document, no more than this.
const MOST: usize = 500;
const MOST_BYTES: usize = 500 << 20;
/// Pixels along the sides of a picture worth keeping.
const SHORT: u32 = 48;
const LONG: u32 = 64;
/// Characters of what a document says about a picture.
const LONGEST_ABOUT: usize = 1000;

/// Something in a document. `T` is what whoever keeps its content calls it.
#[derive(Debug)]
pub struct Enclosed<T> {
    pub content: T,
    pub name: String,
    pub mime: String,
    /// Where it is, counted from 1 like the pages of a [`Reading`](crate::Reading). It may be on several, such as a logo.
    pub pages: Vec<u32>,
    /// The heading or the name of the sheet it stands under.
    pub under: Option<String>,
    /// Its description and caption.
    pub about: String,
    /// What is written in it, if the document knows. Otherwise somebody has to look.
    pub words: Option<String>,
    /// Pixels, if it is a picture.
    pub size: Option<(u32, u32)>,
}

/// Everything that is in a document.
#[derive(Debug)]
pub struct Contents<T> {
    /// In the order of the document.
    pub all: Vec<Enclosed<T>>,
    /// There is more, which was left behind.
    pub is_cut: bool,
}

/// Whether there can be something in this kind of file.
pub fn can_enclose(name: &str, mime: &str) -> bool {
    !matches!(Kind::of(name, mime), None | Some(Kind::Picture | Kind::Text))
}

/// Where something is in a document, in words, or nothing if nobody can tell.
pub fn place(name: &str, mime: &str, pages: &[u32], under: Option<&str>) -> String {
    let numbered = |what: &str| match pages {
        [] => String::new(),
        [page] => format!("{what} {page}"),
        [one, two] => format!("{what}s {one} and {two}"),
        [first, more @ ..] => format!("{what} {first} and {} more", more.len()),
    };
    let is_slides = name.to_lowercase().ends_with(".odp") || mime.ends_with("presentation");
    match Kind::of(name, mime) {
        Some(Kind::Pdf) => numbered("Page"),
        Some(Kind::Slides) => numbered("Slide"),
        Some(Kind::OpenDocument) if is_slides => numbered("Slide"),
        Some(Kind::Book) if under.is_none() => numbered("Chapter"),
        Some(Kind::Mail) => String::new(),
        _ => under.unwrap_or_default().into(),
    }
}

/// Takes a document apart. `keep` stores a content and says what to call it, equal for equal contents. Files come from
/// anywhere, so call this where a crash does no harm.
pub fn enclosed<T: PartialEq, E: From<ReadError>>(
    name: &str,
    mime: &str,
    bytes: &[u8],
    mut keep: impl FnMut(Vec<u8>) -> Result<T, E>,
) -> Result<Contents<T>, E> {
    let mut taker = Taker { keep: &mut keep, all: Vec::new(), is_cut: false, bytes: 0, pictures: 0, failed: None };
    let found = match Kind::of(name, mime).ok_or(ReadError::Unknown)? {
        Kind::Pdf => pdf::take(bytes, &mut taker),
        Kind::Word => office::word::take(bytes, &mut taker),
        Kind::Slides => office::slides::take(bytes, &mut taker),
        Kind::Sheets => office::sheets::take(bytes, &mut taker),
        Kind::OpenDocument => office::open::take(bytes, &mut taker),
        Kind::Book => book::take(bytes, &mut taker),
        Kind::Mail => mail::take(bytes, &mut taker),
        Kind::Web => web::take(&plain(bytes), &mut taker),
        Kind::Picture | Kind::Text => Some(()),
    };
    if let Some(error) = taker.failed {
        return Err(error);
    }
    found.ok_or(ReadError::Damaged)?;
    Ok(Contents { all: taker.all, is_cut: taker.is_cut })
}

/// What a kind of document knows about something in it.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// Its own name. Pictures mostly have none that says anything.
    pub name: Option<String>,
    pub mime: String,
    pub page: Option<u32>,
    pub under: Option<String>,
    pub about: String,
    pub words: Option<String>,
    pub size: Option<(u32, u32)>,
}

pub(crate) trait Take {
    /// Keeps something. Returns its number, or nothing if there is no room for more.
    fn take(&mut self, content: Vec<u8>, found: Found) -> Option<usize>;
    /// Something that was kept is on another page as well.
    fn again(&mut self, number: usize, page: Option<u32>);
    fn is_full(&self) -> bool;

    /// Keeps a picture as it was saved, unless it is only decoration.
    fn take_picture(&mut self, content: Vec<u8>, found: Found) -> Option<usize> {
        let picture = checked(content)?;
        let found = Found { mime: picture.mime.into(), size: Some(picture.size), ..found };
        self.take(picture.content, found)
    }
}

struct Taker<'a, T, E> {
    keep: &'a mut dyn FnMut(Vec<u8>) -> Result<T, E>,
    all: Vec<Enclosed<T>>,
    is_cut: bool,
    bytes: usize,
    pictures: usize,
    failed: Option<E>,
}

impl<T: PartialEq, E> Take for Taker<'_, T, E> {
    fn take(&mut self, content: Vec<u8>, found: Found) -> Option<usize> {
        self.is_cut |= self.all.len() >= MOST || self.bytes + content.len() > MOST_BYTES;
        if self.is_full() || content.is_empty() {
            return None;
        }
        let len = content.len();
        let content = match (self.keep)(content) {
            Ok(content) => content,
            Err(error) => {
                self.failed = Some(error);
                return None;
            }
        };
        let mut about = tidy(&found.about);
        about.truncate(about.floor_char_boundary(LONGEST_ABOUT));
        if let Some(number) = self.all.iter().position(|one| one.content == content) {
            self.again(number, found.page);
            if self.all[number].about.is_empty() {
                self.all[number].about = about;
            }
            return Some(number);
        }
        self.bytes += len;
        let name = match found.name.map(|name| tidy(&name)).filter(|name| !name.is_empty()) {
            Some(name) => name,
            None => {
                self.pictures += 1;
                let ending = ending(&found.mime);
                format!("Picture {}{ending}", self.pictures)
            }
        };
        self.all.push(Enclosed {
            content,
            name,
            mime: found.mime,
            pages: found.page.into_iter().collect(),
            under: found.under.map(|under| tidy(&under)).filter(|under| !under.is_empty()),
            about,
            words: found.words,
            size: found.size,
        });
        Some(self.all.len() - 1)
    }

    fn again(&mut self, number: usize, page: Option<u32>) {
        let pages = &mut self.all[number].pages;
        if let Some(page) = page.filter(|page| !pages.contains(page)) {
            pages.push(page);
        }
    }

    fn is_full(&self) -> bool {
        self.is_cut || self.failed.is_some()
    }
}

/// On one line, with single spaces, and without what databases can't keep.
pub(crate) fn tidy(text: &str) -> String {
    let text = text.replace(|letter: char| letter.is_control(), " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn ending(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/heic" => ".heic",
        "image/avif" => ".avif",
        "image/svg+xml" => ".svg",
        _ => "",
    }
}

struct Picture {
    content: Vec<u8>,
    mime: &'static str,
    size: (u32, u32),
}

/// A picture that shows something, in a format that every program knows.
fn checked(content: Vec<u8>) -> Option<Picture> {
    let known = match image::guess_format(&content) {
        Ok(ImageFormat::Jpeg) => Some("image/jpeg"),
        Ok(ImageFormat::Png) => Some("image/png"),
        Ok(ImageFormat::Gif) => Some("image/gif"),
        Ok(ImageFormat::WebP) => Some("image/webp"),
        _ => None,
    };
    let reader = image::ImageReader::new(std::io::Cursor::new(&content)).with_guessed_format().ok()?;
    let size = reader.into_decoder().ok().map(|mut decoder| {
        let (width, height) = decoder.dimensions();
        // Cameras lie on their side, and only note it.
        let is_turned = matches!(
            decoder.orientation(),
            Ok(Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH)
        );
        if is_turned { (height, width) } else { (width, height) }
    });
    if size.is_some_and(is_small) {
        return None;
    }
    // One that is nearly empty takes next to no room, so others need not be opened for this.
    let is_light = size.is_some_and(|(width, height)| content.len() as u64 * 20 < u64::from(width) * u64::from(height));
    if let (Some(mime), Some(size), false) = (known, size, is_light) {
        return Some(Picture { content, mime, size });
    }
    let picture = hub_media::open(&content).ok().or_else(|| crate::drawing::open(&content))?;
    if is_small(picture.dimensions()) || is_plain(&picture) {
        return None;
    }
    match (known, size) {
        (Some(mime), Some(size)) => Some(Picture { content, mime, size }),
        _ => saved(&picture),
    }
}

pub(crate) fn is_small((width, height): (u32, u32)) -> bool {
    width.min(height) < SHORT || width.max(height) < LONG
}

/// Saves a picture so that nobody sees a difference: one with few colours exactly, and a photo like a camera would.
fn saved(picture: &DynamicImage) -> Option<Picture> {
    let size = picture.dimensions();
    let mut content = Vec::new();
    let few = colours(picture) < 1500;
    if few || picture.color().has_alpha() {
        picture.write_to(&mut std::io::Cursor::new(&mut content), ImageFormat::Png).ok()?;
        Some(Picture { content, mime: "image/png", size })
    } else {
        let picture = DynamicImage::from(picture.to_rgb8());
        picture.write_with_encoder(JpegEncoder::new_with_quality(&mut content, 90)).ok()?;
        Some(Picture { content, mime: "image/jpeg", size })
    }
}

/// The same for a picture that was decoded or drawn already. Gives its content, its kind and its size.
pub(crate) fn packed(picture: &DynamicImage) -> Option<(Vec<u8>, &'static str, (u32, u32))> {
    if is_small(picture.dimensions()) || is_plain(picture) {
        return None;
    }
    saved(picture).map(|picture| (picture.content, picture.mime, picture.size))
}

/// Some pixels from all over the picture.
fn sample(picture: &DynamicImage) -> impl Iterator<Item = [u8; 3]> {
    const SIDE: u32 = 100;
    let (width, height) = picture.dimensions();
    let places = (0..SIDE).flat_map(move |y| (0..SIDE).map(move |x| (x, y)));
    places.map(move |(x, y)| {
        let at = |n: u32, length: u32| ((2 * u64::from(n) + 1) * u64::from(length) / (2 * u64::from(SIDE))) as u32;
        let [r, g, b, a] = picture.get_pixel(at(x, width), at(y, height)).0;
        // As it looks on paper.
        [r, g, b].map(|part| ((u32::from(part) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8)
    })
}

fn colours(picture: &DynamicImage) -> usize {
    sample(picture).collect::<std::collections::HashSet<_>>().len()
}

/// Whether there is nothing to see: one colour, or one that slowly becomes another.
fn is_plain(picture: &DynamicImage) -> bool {
    let all: Vec<[u8; 3]> = sample(picture).collect();
    let far = |a: [u8; 3], b: [u8; 3]| (0..3).map(|n| a[n].abs_diff(b[n])).max().unwrap_or_default() > 12;
    // How often one pixel is unlike the next. A drawing with a few thin lines is still seen.
    let edges = all.windows(2).filter(|pair| far(pair[0], pair[1])).count();
    edges < all.len() / 200
}

/// Whether it is a page that somebody scanned. Its words are read with the document, and there is nothing else on it.
pub(crate) fn is_paper(picture: &DynamicImage) -> bool {
    let all: Vec<[u8; 3]> = sample(picture).collect();
    let light = |pixel: &[u8; 3]| pixel.iter().map(|&part| u32::from(part)).sum::<u32>() / 3;
    let mut lights: Vec<u32> = all.iter().map(light).collect();
    lights.sort_unstable();
    let white = lights[lights.len() * 95 / 100];
    let is_white = |pixel: &&[u8; 3]| {
        let range = pixel.iter().max().unwrap_or(&0) - pixel.iter().min().unwrap_or(&0);
        light(pixel) * 100 > white * 82 && range < 48
    };
    white > 110 && all.iter().filter(is_white).count() * 100 > all.len() * 60
}
