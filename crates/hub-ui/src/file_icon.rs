use std::{collections::HashMap, fs, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Global, Pixels, RenderImage, SharedString, Window, div, img, px};
use image::{Frame, RgbaImage};
use uuid::Uuid;

use crate::{ActiveStyle, Icon};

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

/// All that were asked for, by how many pixels they are wide. `None` is on its way, or not to be had.
#[derive(Default)]
struct Known(HashMap<(Kind, u16), Option<Arc<RenderImage>>>);

impl Global for Known {}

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
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending).to_ascii_lowercase();
    let is_one = (1..=12).contains(&ending.len()) && ending.bytes().all(|letter| letter.is_ascii_alphanumeric());
    if is_one && !LEADS_ELSEWHERE.contains(&ending.as_str()) { ending } else { String::new() }
}

impl RenderOnce for FileIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pixels = (self.size.as_f32() * window.scale_factor()).round().clamp(8., 1024.) as u16;
        let key = (self.kind.clone(), pixels);
        let known = cx.default_global::<Known>().0.get(&key).cloned();
        let picture = known.unwrap_or_else(|| {
            cx.default_global::<Known>().0.insert(key.clone(), None);
            let kind = key.0.clone();
            let asked = cx.background_spawn(async move { ask(&kind, pixels) });
            cx.spawn(async move |cx| {
                let Some(picture) = asked.await else { return };
                cx.update(|cx| {
                    cx.default_global::<Known>().0.insert(key, Some(picture));
                    cx.refresh_windows();
                });
            })
            .detach();
            None
        });
        let place = div().flex_none().size(self.size);
        match picture {
            Some(picture) => place.child(img(picture).size(self.size)),
            // For a moment, or on a system that has none.
            None => {
                let c = &cx.style().colors;
                let icon = if self.kind == Kind::Folder { Icon::Folder } else { Icon::File };
                place.child(icon.size(self.size).text_color(c.text_tertiary.opacity(0.4)))
            }
        }
    }
}

/// Asks the system, which can take a moment. It wants something real to look at, so there is an empty file for that.
fn ask(kind: &Kind, pixels: u16) -> Option<Arc<RenderImage>> {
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
    let mut picture = RgbaImage::from_raw(icon.width, icon.height, icon.pixels)?;
    for_screen(&mut picture);
    Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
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
