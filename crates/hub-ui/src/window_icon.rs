//! What the system shows for a window: in its title bar, with Alt+Tab and on the taskbar.

use std::io::Cursor;

use gpui_kit::{App, Hsla, RenderImage, Rgba, Window};
use hub_icons::{Layer, Lead};
use image::{ImageFormat, RgbaImage};

use crate::{Icon, people};

/// Gives a window the icon of what it shows, painted for the sizes the system uses. Call it again when that changes. Only
/// Windows lets a window that is open change its icon.
pub fn set_window_icon(icon: Icon, window: &mut Window, cx: &mut App) {
    set(window, cx, |pixels, cx| {
        let svg = hub_icons::svg(icon.name(), pixels, Layer::Colors(Lead::default()))?;
        paint(&svg, pixels, cx)
    });
}

/// Gives the window of a chat the face of the person or group. `picture` gets a number of pixels and returns a round
/// picture of that size, if there is one. Otherwise it is their initials in their color.
pub fn set_window_face(
    name: &str,
    picture: impl Fn(u32, &mut App) -> Option<RgbaImage>,
    window: &mut Window,
    cx: &mut App,
) {
    set(window, cx, |pixels, cx| picture(pixels, cx).or_else(|| paint(&initials(name, pixels), pixels, cx)));
}

/// An icon as an `.ico` file, for the places where Windows only takes a file.
pub fn icon_file(icon: Icon, cx: &App) -> Option<Vec<u8>> {
    const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 96, 128];
    let bitmaps: Option<Vec<_>> = SIZES
        .iter()
        .map(|&pixels| {
            let svg = hub_icons::svg(icon.name(), pixels, Layer::Colors(Lead::default()))?;
            Some(hub_icons::windows_bitmap(pixels, paint(&svg, pixels, cx)?.as_raw()))
        })
        .collect();
    let bitmaps = bitmaps?;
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
pub fn icon_png(name: &str, pixels: u32, cx: &App) -> Option<Vec<u8>> {
    let picture = paint(&hub_icons::svg(name, pixels, Layer::Colors(Lead::default()))?, pixels, cx)?;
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
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}"><defs><linearGradient id="c" x1="0" y1="0" x2="1" y2="1"><stop stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient></defs><circle cx="{middle}" cy="{middle}" r="{middle}" fill="url(#c)"/><text x="{middle}" y="{}" text-anchor="middle" font-family="Segoe UI, Onest, sans-serif" font-weight="600" font-size="{size}" fill="white">{words}</text></svg>"#,
        hex(light),
        hex(deep),
        middle + size * 0.355,
    )
}

pub(crate) fn paint(svg: &str, pixels: u32, cx: &App) -> Option<RgbaImage> {
    let image = cx.svg_renderer().render_single_frame(svg.as_bytes(), 1.);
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
fn set(window: &mut Window, cx: &mut App, draw: impl Fn(u32, &mut App) -> Option<RgbaImage>) {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{DestroyIcon, HICON, ICON_BIG, ICON_SMALL, SendMessageW, WM_SETICON},
    };

    let Some(handle) = crate::window::native(window) else { return };
    // The taskbar shows the big one at 24, and the title bar and Alt+Tab the small one at 16.
    for (kind, size) in [(ICON_SMALL, 16.), (ICON_BIG, 24.)] {
        let pixels = (size * window.scale_factor()).round() as u32;
        let Some(icon) = draw(pixels, cx).and_then(|picture| native_icon(&picture)) else { continue };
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
fn set(_: &mut Window, _: &mut App, _: impl Fn(u32, &mut App) -> Option<RgbaImage>) {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::SvgRenderer;

    use super::*;

    #[test]
    fn paints_exactly_as_many_pixels() {
        let svg = hub_icons::svg("calendar", 24, Layer::Colors(Lead::default())).unwrap();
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
