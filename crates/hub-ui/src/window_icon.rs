//! What the system shows for a window: in its title bar, with Alt+Tab and on the taskbar.

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Cursor},
    path::Path,
    sync::Arc,
};

use gpui_kit::{App, Global, Hsla, RenderImage, Rgba, SvgRenderer, Task, Window, WindowId};
use hub_icons::Look;
use image::{ImageFormat, RgbaImage};
use uuid::Uuid;

use crate::{Icon, app_icon::exact, faces::whole_face, people, style::own, turn::Coming};

/// Paints the icons of apps for the system, also far from the window, in the style that people have chosen.
#[derive(Clone)]
pub struct IconPainter {
    painter: SvgRenderer,
    look: Look,
}

impl IconPainter {
    pub fn of(cx: &App) -> Self {
        Self { painter: cx.svg_renderer(), look: own(cx).app_icons }
    }

    /// Icons that were painted in another style are not right any more.
    pub fn look(&self) -> Look {
        self.look
    }

    /// `air` is how much of the picture stays free on each side of the tile.
    fn drawing(&self, icon: Icon, pixels: u32, air: f32) -> Option<String> {
        hub_icons::app_svg(icon.name(), pixels, self.look, air)
    }

    /// For a window, and for the corner by the clock.
    pub(crate) fn picture(&self, icon: Icon, pixels: u32) -> Option<RgbaImage> {
        self.paint(&self.drawing(icon, pixels, IconFile::Ico.air(pixels))?)
    }

    /// The icon as a `.png` file.
    pub fn png(&self, icon: Icon, pixels: u32) -> Option<Vec<u8>> {
        png(&self.paint(&self.drawing(icon, pixels, IconFile::Png.air(pixels))?)?)
    }

    fn paint(&self, svg: &str) -> Option<RgbaImage> {
        let image = exact(svg, &self.painter)?;
        // gpui has blue, green, red and opacity in its pictures.
        let mut bytes = image.as_bytes(0)?.to_vec();
        bytes.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
        let [width, height] = [image.size(0).width, image.size(0).height].map(|side| i32::from(side) as u32);
        RgbaImage::from_raw(width, height, bytes)
    }
}

/// Gives a window the icon of what it shows, painted for the sizes the system uses. Call it again when that changes. Only
/// Windows lets a window that is open change its icon.
pub fn set_window_icon(icon: Icon, window: &mut Window, cx: &mut App) {
    let painter = IconPainter::of(cx);
    set(window, cx, move |pixels| painter.picture(icon, pixels));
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

/// Gives the window of a group the emoji that stands for it.
pub fn set_window_emoji(emoji: &str, window: &mut Window, cx: &mut App) {
    let Some(emoji) = hub_emoji::find(emoji) else { return };
    let painter = cx.svg_renderer();
    set(window, cx, move |pixels| paint(&hub_emoji::svg(emoji, pixels)?, pixels, &painter));
}

/// Gives a small window the icon of the one that it belongs to.
pub(crate) fn share_icon(of: WindowId, window: &mut Window, cx: &mut App) {
    if let Some((draw, _)) = cx.default_global::<Icons>().0.get(&of) {
        let draw = draw.clone();
        set_drawn(window, cx, draw);
    }
}

/// Paints an icon at this many pixels.
type Draw = Arc<dyn Fn(u32) -> Option<RgbaImage> + Send + Sync>;

/// What paints the icon of each window, and what brings it there.
#[derive(Default)]
struct Icons(HashMap<WindowId, (Draw, Task<()>)>);

impl Global for Icons {}

/// Forgets a window that is closed.
pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Icons>().0.remove(&window);
}

/// Paints an icon in the background, and brings it to the window unless that has got another one meanwhile. Words in an
/// icon need the fonts of the computer, and finding all of them can take a second for the first one.
fn set(window: &mut Window, cx: &mut App, draw: impl Fn(u32) -> Option<RgbaImage> + Send + Sync + 'static) {
    set_drawn(window, cx, Arc::new(draw));
}

fn set_drawn(window: &mut Window, cx: &mut App, draw: Draw) {
    if !cfg!(target_os = "windows") {
        return;
    }
    // The taskbar shows the big one at 24, and the title bar and Alt+Tab the small one at 16.
    let sizes = [16., 24.].map(|size| (size * window.scale_factor()).round() as u32);
    // A new window shows itself with its icon.
    let coming = Coming::new(cx);
    let paint = draw.clone();
    let painting = cx.background_executor().spawn(async move { sizes.map(|pixels| paint(pixels)) });
    let bringing = window.spawn(cx, async move |cx| {
        let [small, large] = painting.await;
        // One that is closing needs none.
        let _ = cx.update(|window, _| give(small.as_ref(), large.as_ref(), window));
        drop(coming);
    });
    cx.default_global::<Icons>().0.insert(window.window_handle().window_id(), (draw, bringing));
}

/// What the file of an icon is, for the places where the system only takes a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconFile {
    /// For Windows, with a picture for each size.
    Ico,
    /// For a Mac, the same.
    Icns,
    /// For Linux, with one large picture.
    Png,
}

impl IconFile {
    /// The one that this system takes.
    pub const HERE: Self = match () {
        () if cfg!(target_os = "windows") => Self::Ico,
        () if cfg!(target_os = "macos") => Self::Icns,
        () => Self::Png,
    };

    /// How the names of such files end.
    pub fn ending(self) -> &'static str {
        match self {
            Self::Ico => "ico",
            Self::Icns => "icns",
            Self::Png => "png",
        }
    }

    /// How large the pictures in it are.
    fn sizes(self) -> &'static [u32] {
        match self {
            Self::Ico => &[16, 20, 24, 32, 40, 48, 64, 96, 128],
            Self::Icns => &[16, 32, 64, 128, 256, 512, 1024],
            Self::Png => &[256],
        }
    }

    /// How much stays free on each side of the tile, for its shadow. A Mac wants as much as all its icons have. On the
    /// taskbar and in lists, every pixel counts.
    fn air(self, pixels: u32) -> f32 {
        match self {
            Self::Icns => 0.098,
            _ if pixels <= 32 => 0.,
            Self::Ico | Self::Png => 0.045,
        }
    }

    /// Puts the pictures into a file. There is one for each size.
    fn pack(self, pictures: Vec<RgbaImage>) -> Option<Vec<u8>> {
        match self {
            Self::Ico => Some(ico(&pictures)),
            Self::Icns => icns(&pictures),
            Self::Png => png(pictures.first()?),
        }
    }
}

/// Keeps an icon as a file. Says whether there was one before with another picture. It paints only what has changed, but
/// that takes a moment, so nobody should wait for it.
pub fn keep_icon_file(icon: Icon, kind: IconFile, path: &Path, painter: &IconPainter) -> io::Result<bool> {
    let no_picture = || io::Error::other("the icon cannot be painted");
    let drawings: Option<Vec<_>> =
        kind.sizes().iter().map(|&pixels| painter.drawing(icon, pixels, kind.air(pixels))).collect();
    let drawings = drawings.ok_or_else(no_picture)?;
    // Behind the pictures, where nobody else looks, stands what they were painted from.
    let mark = mark_of(&drawings);
    let before = fs::read(path).ok();
    if before.as_ref().is_some_and(|file| file.ends_with(&mark)) {
        return Ok(false);
    }
    let pictures = drawings.iter().map(|svg| painter.paint(svg));
    let mut file = pictures.collect::<Option<_>>().and_then(|all| kind.pack(all)).ok_or_else(no_picture)?;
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

/// A list of the pictures, and then their bitmaps.
fn ico(pictures: &[RgbaImage]) -> Vec<u8> {
    let bitmaps: Vec<_> =
        pictures.iter().map(|picture| hub_icons::windows_bitmap(picture.width(), picture.as_raw())).collect();
    let mut file: Vec<u8> = [0_u16, 1, pictures.len() as u16].iter().flat_map(|part| part.to_le_bytes()).collect();
    let mut start = file.len() + 16 * pictures.len();
    for (picture, bitmap) in pictures.iter().zip(&bitmaps) {
        file.extend([picture.width() as u8, picture.height() as u8, 0, 0, 1, 0, 32, 0]);
        file.extend((bitmap.len() as u32).to_le_bytes());
        file.extend((start as u32).to_le_bytes());
        start += bitmap.len();
    }
    file.extend(bitmaps.into_iter().flatten());
    file
}

/// Every picture as a `.png` file, behind the name for its size and how long it is. A screen with twice as many pixels has
/// names of its own for the same pictures.
fn icns(pictures: &[RgbaImage]) -> Option<Vec<u8>> {
    let mut parts = Vec::new();
    for picture in pictures {
        let names: &[&[u8; 4]] = match picture.width() {
            16 => &[b"icp4"],
            32 => &[b"icp5", b"ic11"],
            64 => &[b"ic12"],
            128 => &[b"ic07"],
            256 => &[b"ic08", b"ic13"],
            512 => &[b"ic09", b"ic14"],
            1024 => &[b"ic10"],
            _ => return None,
        };
        let png = png(picture)?;
        for name in names {
            parts.extend_from_slice(*name);
            parts.extend((png.len() as u32 + 8).to_be_bytes());
            parts.extend(&png);
        }
    }
    let mut file = b"icns".to_vec();
    file.extend((parts.len() as u32 + 8).to_be_bytes());
    file.extend(parts);
    Some(file)
}

fn png(picture: &RgbaImage) -> Option<Vec<u8>> {
    let mut file = Cursor::new(Vec::new());
    picture.write_to(&mut file, ImageFormat::Png).ok()?;
    Some(file.into_inner())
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
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}"><defs><linearGradient id="c" x1="0" y1="0" x2="1" y2="1"><stop stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient></defs><circle cx="{middle}" cy="{middle}" r="{middle}" fill="url(#c)"/><text x="{middle}" y="{}" text-anchor="middle" font-family="Segoe UI, Inter, sans-serif" font-weight="600" font-size="{size}" fill="white">{words}</text></svg>"#,
        hex(light),
        hex(deep),
        middle + size * 0.355,
    )
}

pub(crate) fn paint(svg: &str, pixels: u32, painter: &SvgRenderer) -> Option<RgbaImage> {
    paint_wide(svg, (pixels, pixels), painter)
}

/// The same for something that is not as high as it is wide.
pub(crate) fn paint_wide(svg: &str, size: (u32, u32), painter: &SvgRenderer) -> Option<RgbaImage> {
    let image = painter.render_single_frame(svg.as_bytes(), 1.);
    let image = image.inspect_err(|error| tracing::warn!(%error, "the icon of a window cannot be painted")).ok()?;
    halve(&image, size)
}

/// gpui paints twice as large as asked, in blue, green, red and opacity.
fn halve(image: &RenderImage, (width, height): (u32, u32)) -> Option<RgbaImage> {
    let bytes = image.as_bytes(0)?;
    let across = i32::from(image.size(0).width) as usize;
    if across != width as usize * 2 || bytes.len() != across * height as usize * 2 * 4 {
        return None;
    }
    Some(RgbaImage::from_fn(width, height, |x, y| {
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
    use super::*;

    #[test]
    fn paints_a_file_only_when_the_drawing_changes() {
        let painter = IconPainter { painter: SvgRenderer::new(Arc::new(())), look: Look::Default };
        let folder = std::env::temp_dir().join(format!("hub-icons-{}", std::process::id()));
        let path = folder.join("calendar.ico");
        let keep = |icon| keep_icon_file(icon, IconFile::Ico, &path, &painter).unwrap();
        assert!(!keep(Icon::Calendar), "there was none before");
        let first = fs::read(&path).unwrap();
        // The first picture begins right after the list.
        let count = IconFile::Ico.sizes().len();
        assert_eq!((&first[..6], first[18] as usize), (&[0, 0, 1, 0, count as u8, 0][..], 6 + 16 * count));
        assert!(!keep(Icon::Calendar), "it is right already");
        assert!(keep(Icon::Settings), "another drawing");
        assert_ne!(fs::read(&path).unwrap(), first);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_mac_finds_every_picture() {
        let pictures: Vec<_> = IconFile::Icns.sizes().iter().map(|&pixels| RgbaImage::new(pixels, pixels)).collect();
        let file = icns(&pictures).unwrap();
        let length = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((&file[..4], length(4)), (&b"icns"[..], file.len()));
        let (mut at, mut found) = (8, Vec::new());
        while at < file.len() {
            let picture = image::load_from_memory(&file[at + 8..at + length(at + 4)]).unwrap();
            found.push((String::from_utf8_lossy(&file[at..at + 4]).into_owned(), picture.width()));
            at += length(at + 4);
        }
        let expected = [("icp4", 16), ("icp5", 32), ("ic11", 32), ("ic12", 64), ("ic07", 128)];
        let large = [("ic08", 256), ("ic13", 256), ("ic09", 512), ("ic14", 512), ("ic10", 1024)];
        let expected: Vec<_> = expected.into_iter().chain(large).map(|(name, size)| (name.to_owned(), size)).collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn an_app_has_a_tile_in_its_color() {
        let picture = |look, pixels| {
            let painter = IconPainter { painter: SvgRenderer::new(Arc::new(())), look };
            painter.picture(Icon::Calendar, pixels).unwrap()
        };
        let red = picture(Look::Default, 24);
        assert_eq!(red.dimensions(), (24, 24));
        let [r, g, b, a] = red.get_pixel(2, 12).0;
        assert!(r > 200 && g < 120 && b < 120 && a == 255, "{r} {g} {b} {a}");
        assert_eq!(red.get_pixel(0, 0)[3], 0, "its corners are round");
        assert_ne!(red, picture(Look::Dark, 24));
        assert_eq!(picture(Look::Default, 96).get_pixel(1, 48)[3] / 128, 0, "a large one has air around it");
    }

    #[test]
    fn paints_exactly_as_many_pixels() {
        let painter = SvgRenderer::new(Arc::new(()));
        let image = painter.render_single_frame(initials("Ada", 24).as_bytes(), 1.).unwrap();
        assert_eq!(halve(&image, (24, 24)).unwrap().dimensions(), (24, 24));
        assert!(halve(&image, (23, 23)).is_none());
    }
}
