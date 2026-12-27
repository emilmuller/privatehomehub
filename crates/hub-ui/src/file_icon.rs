use std::{
    collections::HashMap,
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    sync::Arc,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Global, Pixels, RenderImage, SharedString, Window, div, img, px};
use image::{Frame, RgbaImage};
use parking_lot::Mutex;

use crate::{ActiveStyle, Icon, file_kind};

/// The icon that this computer shows for a kind of file, or for folders, so that people see at once what it is.
///
/// ```ignore
/// FileIcon::of("Letter.pdf").size(px(16.))
/// ```
#[derive(IntoElement)]
pub struct FileIcon {
    kind: Kind,
    size: Pixels,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Kind {
    Folder,
    /// By the ending, which is empty if it says nothing.
    File(SharedString),
}

/// What the system said when it was asked for an icon.
#[derive(Clone)]
enum Answer {
    /// It takes a few milliseconds.
    Waiting,
    Nothing,
    Picture(Arc<RenderImage>),
}

/// All that were asked for, by how many pixels they are wide.
#[derive(Default)]
struct Known(HashMap<(Kind, u16), Answer>);

impl Global for Known {}

impl Known {
    /// The picture that is closest in size, for the moment until the right one is there. A much smaller one would be a blur
    /// that turns into something else.
    fn like(&self, kind: &Kind, pixels: u16) -> Option<Arc<RenderImage>> {
        let of_kind = self.0.iter().filter(|((known, _), _)| known == kind);
        let there = of_kind.filter_map(|((_, size), answer)| match answer {
            Answer::Picture(picture) if size * 3 >= pixels * 2 => Some((size.abs_diff(pixels), picture.clone())),
            _ => None,
        });
        there.min_by_key(|(off, _)| *off).map(|(_, picture)| picture)
    }
}

impl FileIcon {
    pub fn folder() -> Self {
        Self { kind: Kind::Folder, size: px(16.) }
    }

    /// By the name of the file.
    pub fn of(name: &str) -> Self {
        Self { kind: Kind::File(ending(name).into()), size: px(16.) }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}

/// Names come from other people, so only what is surely an ending is asked for.
fn ending(name: &str) -> String {
    // The system would look into these for the icon of something else.
    const LEADS_ELSEWHERE: [&str; 4] = ["lnk", "url", "scf", "pif"];
    let ending = hub_words::ending(name);
    let is_one = (1..=12).contains(&ending.len()) && ending.bytes().all(|letter| letter.is_ascii_alphanumeric());
    if is_one && !LEADS_ELSEWHERE.contains(&ending.as_str()) { ending } else { String::new() }
}

impl RenderOnce for FileIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pixels = (self.size.as_f32() * window.scale_factor()).round().clamp(8., 1024.) as u16;
        let key = (self.kind.clone(), pixels);
        let known = cx.try_global::<Known>().and_then(|known| known.0.get(&key).cloned());
        let answer = known.unwrap_or_else(|| {
            cx.default_global::<Known>().0.insert(key.clone(), Answer::Waiting);
            let kind = key.0.clone();
            let asked = cx.background_spawn(async move { ask(&kind, pixels) });
            cx.spawn(async move |cx| {
                let answer = asked.await.map_or(Answer::Nothing, Answer::Picture);
                cx.update(|cx| {
                    cx.default_global::<Known>().0.insert(key, answer);
                    cx.draw_changed();
                });
            })
            .detach();
            Answer::Waiting
        });
        let like = |cx: &App| cx.try_global::<Known>()?.like(&self.kind, pixels);
        let answer = match answer {
            Answer::Picture(picture) => Answer::Picture(picture),
            other => like(cx).map_or(other, Answer::Picture),
        };
        let place = div().flex_none().size(self.size);
        match answer {
            Answer::Picture(picture) => place.child(img(picture).size(self.size)),
            // Something else for these few milliseconds would only flash.
            Answer::Waiting => place,
            Answer::Nothing => {
                let c = &cx.style().colors;
                let icon = if self.kind == Kind::Folder { Icon::Folder } else { Icon::File };
                place.child(icon.size(self.size).text_color(c.text_tertiary.opacity(0.4)))
            }
        }
    }
}

/// Asks the system, which can take a moment. For files that no program here is for, it only has an empty page, which says
/// less than the icon of files much like them.
fn ask(kind: &Kind, pixels: u16) -> Option<Arc<RenderImage>> {
    let mut picture = of_system(kind, pixels)?;
    if let Kind::File(ending) = kind
        && let Some(like) = file_kind::well_known(ending)
        && is_empty_page(&picture, pixels)
    {
        picture = of_system(&Kind::File(like.into()), pixels).unwrap_or(picture);
    }
    for_screen(&mut picture);
    Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
}

/// Whether the system shows the same for files that surely nobody has a program for.
fn is_empty_page(picture: &RgbaImage, pixels: u16) -> bool {
    /// By how many pixels they are wide.
    static PAGES: Mutex<Option<HashMap<u16, u64>>> = Mutex::new(None);
    let mark = |picture: &RgbaImage| BuildHasherDefault::<DefaultHasher>::default().hash_one(picture.as_raw());
    let mut pages = PAGES.lock();
    let page = *pages.get_or_insert_default().entry(pixels).or_insert_with(|| {
        // Something else than what every picture has, if there is none.
        of_system(&Kind::File("nobodyhas1".into()), pixels).as_ref().map_or(0, mark)
    });
    mark(picture) == page
}

/// A browser has no icons for files.
#[cfg(target_family = "wasm")]
fn of_system(_: &Kind, _: u16) -> Option<RgbaImage> {
    None
}

/// The system wants something real to look at, so there is an empty file for that.
#[cfg(not(target_family = "wasm"))]
fn of_system(kind: &Kind, pixels: u16) -> Option<RgbaImage> {
    use std::fs;

    use uuid::Uuid;

    let around = std::env::temp_dir().join(format!("homehub-icon-{}", Uuid::new_v4()));
    let path = match kind {
        Kind::Folder => around.join("folder"),
        Kind::File(ending) if ending.is_empty() => around.join("file"),
        Kind::File(ending) => around.join(format!("file.{ending}")),
    };
    let made = match kind {
        Kind::Folder => fs::create_dir_all(&path),
        Kind::File(_) => fs::create_dir_all(&around).and_then(|()| fs::write(&path, "\n")),
    };
    let icon = made.ok().and_then(|()| match file_icon_provider::get_file_icon(&path, pixels) {
        Ok(icon) => Some(icon),
        Err(error) => {
            tracing::debug!(%error, ?kind, "the system has no icon");
            None
        }
    });
    let _ = fs::remove_dir_all(&around);
    let icon = icon?;
    RgbaImage::from_raw(icon.width, icon.height, icon.pixels)
}

/// Windows and macOS give colours that are darkened by how clear they are, and the graphics card wants blue first.
fn for_screen(picture: &mut RgbaImage) {
    let darkened = !cfg!(target_os = "linux")
        && picture.pixels().all(|pixel| pixel.0[..3].iter().all(|color| *color <= pixel.0[3]));
    for pixel in picture.pixels_mut() {
        let [red, green, blue, clear] = pixel.0;
        let full = |color: u8| match clear {
            1.. if darkened => (u32::from(color) * 255 / u32::from(clear)).min(255) as u8,
            _ => color,
        };
        pixel.0 = [full(blue), full(green), full(red), clear];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_endings_are_asked_for() {
        assert_eq!(ending("Letter.old.PDF"), "pdf");
        for name in ["README", "a.b/c", "x.lnk", "x.URL", "wait...", "x. pdf", "x.ünd", "x.averyveryverylong"] {
            assert_eq!(ending(name), "", "{name}");
        }
    }
}
