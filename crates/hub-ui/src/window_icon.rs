//! What the system shows for a window: in its title bar, with Alt+Tab and on the taskbar.

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Cursor},
    path::Path,
};

use gpui_kit::{App, Global, Hsla, RenderImage, Rgba, SvgRenderer, Task, Window, WindowId};
use hub_icons::{Layer, Lead};
use image::{ImageFormat, RgbaImage};
use uuid::Uuid;

use crate::{Icon, faces::whole_face, people, turn::Coming};

/// Gives a window the icon of what it shows, painted for the sizes the system uses. Call it again when that changes. Only
/// Windows lets a window that is open change its icon.
pub fn set_window_icon(icon: Icon, window: &mut Window, cx: &mut App) {
    let painter = cx.svg_renderer();
    set(window, cx, move |pixels| paint(&drawing(icon.name(), pixels)?, pixels, &painter));
}

/// Gives the window of a chat the face of the person or group. Without a picture it is their initials in their color.
pub fn set_window_face(name: &str, person: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let (name, painter) = (name.to_owned(), cx.svg_renderer());
    let face = person.and_then(|person| whole_face(person, cx));
    set(window, cx, move |pixels| match &face {
        Some(face) => Some(face.icon(pixels)),
        None => paint(&initials(&name, pixels), pixels, &painter),
    });
}

/// The icons that are on their way to a window.
#[derive(Default)]
struct Bringing(HashMap<WindowId, Task<()>>);

impl Global for Bringing {}

/// Forgets a window that is closed.
pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Bringing>().0.remove(&window);
}

/// Paints an icon in the background, and brings it to the window unless that has got another one meanwhile. Words in an
/// icon need the fonts of the computer, and finding all of them can take a second for the first one.
fn set(window: &mut Window, cx: &mut App, draw: impl Fn(u32) -> Option<RgbaImage> + Send + 'static) {
    if !cfg!(target_os = "windows") {
        return;
    }
    // The taskbar shows the big one at 24, and the title bar and Alt+Tab the small one at 16.
    let sizes = [16., 24.].map(|size| (size * window.scale_factor()).round() as u32);
    // A new window shows itself with its icon.
    let coming = Coming::new(cx);
    let painting = cx.background_executor().spawn(async move { sizes.map(draw) });
    let bringing = window.spawn(cx, async move |cx| {
        let [small, large] = painting.await;
        // One that is closing needs none.
        let _ = cx.update(|window, _| give(small.as_ref(), large.as_ref(), window));
        drop(coming);
    });
    cx.default_global::<Bringing>().0.insert(window.window_handle().window_id(), bringing);
}

/// How large the pictures in an `.ico` file are.
const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 96, 128];

/// Keeps an icon as an `.ico` file, for the places where Windows only takes a file. Says whether there was one before with
/// another picture. It paints only what has changed, but that takes a moment, so nobody should wait for it.
pub fn keep_icon_file(icon: Icon, path: &Path, painter: &SvgRenderer) -> io::Result<bool> {
    let no_picture = || io::Error::other("the icon cannot be painted");
    let drawings: Option<Vec<_>> = SIZES.iter().map(|&pixels| drawing(icon.name(), pixels)).collect();
    let drawings = drawings.ok_or_else(no_picture)?;
    // Behind the pictures, where nobody else looks, stands what they were painted from.
    let mark = mark_of(&drawings);
    let before = fs::read(path).ok();
    if before.as_ref().is_some_and(|file| file.ends_with(&mark)) {
        return Ok(false);
    }
    let mut file = icon_file(&drawings, painter).ok_or_else(no_picture)?;
    file.extend(mark);
    fs::create_dir_all(path.parent().unwrap_or(Path::new("")))?;
    fs::write(path, file)?;
    Ok(before.is_some())
}

/// The same for the same drawings.
fn mark_of(drawings: &[String]) -> [u8; 8] {
    let mut hasher = DefaultHasher::new();
    drawings.hash(&mut hasher);
    hasher.finish().to_le_bytes()
}

/// `drawings` has one for each of the [`SIZES`].
fn icon_file(drawings: &[String], painter: &SvgRenderer) -> Option<Vec<u8>> {
    let paint = |(svg, &pixels): (&String, &u32)| {
        Some(hub_icons::windows_bitmap(pixels, paint(svg, pixels, painter)?.as_raw()))
    };
    let bitmaps: Vec<_> = drawings.iter().zip(&SIZES).map(paint).collect::<Option<_>>()?;
    // A list of them, and then the bitmaps themselves.
    let mut file: Vec<u8> = [0_u16, 1, SIZES.len() as u16].iter().flat_map(|part| part.to_le_bytes()).collect();
    let mut start = file.len() + 16 * SIZES.len();
    for (pixels, bitmap) in SIZES.iter().zip(&bitmaps) {
        file.extend([*pixels as u8, *pixels as u8, 0, 0, 1, 0, 32, 0]);
        file.extend((bitmap.len() as u32).to_le_bytes());
        file.extend((start as u32).to_le_bytes());
        start += bitmap.len();
    }
    file.extend(bitmaps.into_iter().flatten());
    Some(file)
}

/// The icon with this name as a `.png` file.
pub fn icon_png(name: &str, pixels: u32, painter: &SvgRenderer) -> Option<Vec<u8>> {
    let picture = paint(&drawing(name, pixels)?, pixels, painter)?;
    let mut file = Cursor::new(Vec::new());
    picture.write_to(&mut file, ImageFormat::Png).ok()?;
    Some(file.into_inner())
}

/// The icon with this name as an SVG in its own colors.
pub(crate) fn drawing(name: &str, pixels: u32) -> Option<String> {
    hub_icons::svg(name, pixels, Layer::Colors(Lead::default()))
}

/// A color as SVG writes it.
pub(crate) fn hex(color: Hsla) -> String {
    let color = Rgba::from(color);
    let [r, g, b] = [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn initials(name: &str, pixels: u32) -> String {
    let (light, deep) = people::colors_of(name);
    let words = people::initials(name).replace('&', "&amp;").replace('<', "&lt;");
    let middle = pixels as f32 / 2.;
    // Two letters only fit in a small circle if they are large in it.
    let size = pixels as f32 * if pixels < 30 { 0.5 } else { 0.42 };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}"><defs><linearGradient id="c" x1="0" y1="0" x2="1" y2="1"><stop stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient></defs><circle cx="{middle}" cy="{middle}" r="{middle}" fill="url(#c)"/><text x="{middle}" y="{}" text-anchor="middle" font-family="Segoe UI, Onest, sans-serif" font-weight="600" font-size="{size}" fill="white">{words}</text></svg>"#,
        hex(light),
        hex(deep),
        middle + size * 0.355,
    )
}

pub(crate) fn paint(svg: &str, pixels: u32, painter: &SvgRenderer) -> Option<RgbaImage> {
    let image = painter.render_single_frame(svg.as_bytes(), 1.);
    let image = image.inspect_err(|error| tracing::warn!(%error, "the icon of a window cannot be painted")).ok()?;
    halve(&image, pixels)
}

/// gpui paints twice as large as asked, in blue, green, red and opacity.
fn halve(image: &RenderImage, pixels: u32) -> Option<RgbaImage> {
    let bytes = image.as_bytes(0)?;
    let across = i32::from(image.size(0).width) as usize;
    if across != pixels as usize * 2 || bytes.len() != across * across * 4 {
        return None;
    }
    Some(RgbaImage::from_fn(pixels, pixels, |x, y| {
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, down)| {
            let at = ((y as usize * 2 + down) * across + x as usize * 2 + right) * 4;
            [bytes[at + 2], bytes[at + 1], bytes[at], bytes[at + 3]].map(u32::from)
        });
        let opacity = four.iter().map(|pixel| pixel[3]).sum::<u32>();
        // What cannot be seen has no say in the color.
        let color = |part: usize| (four.iter().map(|p| p[part] * p[3]).sum::<u32>() / opacity.max(1)) as u8;
        image::Rgba([color(0), color(1), color(2), (opacity / 4) as u8])
    }))
}

/// An icon that Windows can show. Whoever takes it has to destroy it.
#[cfg(target_os = "windows")]
pub(crate) fn native_icon(picture: &RgbaImage) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, LR_DEFAULTCOLOR};

    /// The version that Windows wants to read here since Windows 3.
    const VERSION: u32 = 0x0003_0000;

    let pixels = picture.width();
    let bitmap = hub_icons::windows_bitmap(pixels, picture.as_raw());
    // SAFETY: Windows copies the bitmap during the call.
    #[allow(unsafe_code)]
    let icon =
        unsafe { CreateIconFromResourceEx(&bitmap, true, VERSION, pixels as i32, pixels as i32, LR_DEFAULTCOLOR) };
    icon.inspect_err(|error| tracing::warn!(%error, "Windows does not take an icon")).ok()
}

#[cfg(target_os = "windows")]
fn give(small: Option<&RgbaImage>, large: Option<&RgbaImage>, window: &Window) {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{DestroyIcon, HICON, ICON_BIG, ICON_SMALL, SendMessageW, WM_SETICON},
    };

    let Some(handle) = crate::window::native(window) else { return };
    for (kind, picture) in [(ICON_SMALL, small), (ICON_BIG, large)] {
        let Some(icon) = picture.and_then(native_icon) else { continue };
        // SAFETY: the window is open for as long as it is borrowed. It keeps the new icon, and gives back the one that this
        // function made for it before, or none. Icons of the program itself are not set this way, so none is destroyed.
        #[allow(unsafe_code)]
        unsafe {
            let before = SendMessageW(handle, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            if before.0 != 0 {
                let _ = DestroyIcon(HICON(before.0 as *mut _));
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn give(_: Option<&RgbaImage>, _: Option<&RgbaImage>, _: &Window) {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn paints_a_file_only_when_the_drawing_changes() {
        let painter = SvgRenderer::new(Arc::new(()));
        let folder = std::env::temp_dir().join(format!("hub-icons-{}", std::process::id()));
        let path = folder.join("calendar.ico");
        let keep = |icon| keep_icon_file(icon, &path, &painter).unwrap();
        assert!(!keep(Icon::Calendar), "there was none before");
        let first = fs::read(&path).unwrap();
        // The first picture begins right after the list.
        assert_eq!((&first[..6], first[18] as usize), (&[0, 0, 1, 0, SIZES.len() as u8, 0][..], 6 + 16 * SIZES.len()));
        assert!(!keep(Icon::Calendar), "it is right already");
        assert!(keep(Icon::Settings), "another drawing");
        assert_ne!(fs::read(&path).unwrap(), first);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn paints_exactly_as_many_pixels() {
        let svg = drawing("calendar", 24).unwrap();
        let image = SvgRenderer::new(Arc::new(())).render_single_frame(svg.as_bytes(), 1.).unwrap();
        let picture = halve(&image, 24).unwrap();
        assert_eq!(picture.dimensions(), (24, 24));
        // Blue at the top, and nothing in the corner.
        let top = picture.get_pixel(12, 5);
        assert!(top[2] > top[0] && top[3] == 255, "{top:?}");
        assert_eq!(picture.get_pixel(0, 0)[3], 0);
        assert!(halve(&image, 23).is_none());
    }
}
