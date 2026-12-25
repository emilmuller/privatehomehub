//! What stands under the pointer when somebody drags files from the app to another program.
//!
//! As soon as the pointer leaves the window, the system draws it instead of gpui. A Mac takes the picture of the file.
//! Windows asks the window for one and otherwise shows an empty sheet, which says nothing about what is on its way.

use gpui_kit::{RenderImage, Window};

/// How wide or high it is at most.
#[cfg(any(windows, test))]
const LONGEST: f32 = 112.;
#[cfg(any(windows, test))]
const ROUND: f32 = 6.;

/// Files dragged out of the window look like this from now on, until it is called again.
pub fn drag_picture(picture: &RenderImage, window: &Window) {
    #[cfg(windows)]
    if let Some(handle) = crate::window::native(window)
        && let Some(drawn) = draw(picture, window.scale_factor())
    {
        system::keep(handle, drawn);
    }
    #[cfg(not(windows))]
    let _ = (picture, window);
}

/// The picture in the size it is shown in, with round corners, the way Windows wants it: blue first, and each color as
/// strong as the pixel is.
#[cfg(any(windows, test))]
fn draw(picture: &RenderImage, scale: f32) -> Option<image::RgbaImage> {
    let size = picture.size(0);
    let (wide, high) = (u32::try_from(size.width.0).ok()?, u32::try_from(size.height.0).ok()?);
    let whole = image::RgbaImage::from_raw(wide, high, picture.as_bytes(0)?.to_vec())?;
    let share = LONGEST * scale / wide.max(high) as f32;
    let fits = |long: u32| ((long as f32 * share).round() as u32).max(1);
    let mut small = image::imageops::resize(&whole, fits(wide), fits(high), image::imageops::FilterType::Triangle);
    let (wide, high) = (small.width() as f32, small.height() as f32);
    let round = (ROUND * scale).min(wide / 2.).min(high / 2.);
    for (x, y, pixel) in small.enumerate_pixels_mut() {
        // How far it is from the middle of the nearest corner, if it is in one.
        let into = |at: u32, long: f32| {
            let at = at as f32 + 0.5;
            (round - at).max(at - (long - round)).max(0.)
        };
        let covered = (round + 0.5 - into(x, wide).hypot(into(y, high))).clamp(0., 1.);
        let strong = f32::from(pixel.0[3]) / 255. * covered;
        let [blue, green, red, _] = pixel.0.map(|color| (f32::from(color) * strong).round() as u8);
        pixel.0 = [blue, green, red, (strong * 255.).round() as u8];
    }
    Some(small)
}

#[cfg(windows)]
mod system {
    use std::{cell::RefCell, collections::HashMap};

    use image::RgbaImage;
    use windows::Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, HBITMAP},
        UI::{
            Shell::{DI_GETDRAGIMAGE, DefSubclassProc, RemoveWindowSubclass, SHDRAGIMAGE, SetWindowSubclass},
            WindowsAndMessaging::{RegisterWindowMessageW, WM_NCDESTROY},
        },
    };

    /// Tells what listens here from what others listen with.
    const WATCH: usize = 0x6472_6167;
    /// No color stands for see-through, because every pixel says that itself.
    const NO_COLOR: COLORREF = COLORREF(0xFFFF_FFFF);

    thread_local! {
        /// By window.
        static KEPT: RefCell<HashMap<isize, RgbaImage>> = RefCell::default();
        static ASKS: u32 = {
            // SAFETY: the name lives as long as the program.
            #[allow(unsafe_code)]
            unsafe { RegisterWindowMessageW(DI_GETDRAGIMAGE) }
        };
    }

    pub fn keep(window: HWND, picture: RgbaImage) {
        let is_known = KEPT.with_borrow_mut(|all| all.insert(window.0 as isize, picture)).is_some();
        if is_known {
            return;
        }
        // SAFETY: `watch` has the form that Windows wants, and stops listening when the window goes away.
        #[allow(unsafe_code)]
        let listens = unsafe { SetWindowSubclass(window, Some(watch), WATCH, 0) };
        if !listens.as_bool() {
            tracing::warn!("files dragged out of a window have no picture");
        }
    }

    /// Called by Windows for every message to a window that files were dragged out of.
    #[allow(unsafe_code)]
    unsafe extern "system" fn watch(window: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if message == WM_NCDESTROY {
            // SAFETY: Windows calls this with a window that is there, on the thread it belongs to.
            let _ = unsafe { RemoveWindowSubclass(window, Some(watch), WATCH) };
            KEPT.with_borrow_mut(|all| all.remove(&(window.0 as isize)));
        } else if message == ASKS.with(|asks| *asks) && l.0 != 0 {
            let answer = KEPT.with_borrow(|all| answer(all.get(&(window.0 as isize))?));
            if let Some(answer) = answer {
                // SAFETY: with this message comes the place for the answer, which nobody else uses until it is given.
                unsafe { (l.0 as *mut SHDRAGIMAGE).write(answer) };
                return LRESULT(1);
            }
        }
        // SAFETY: everything goes on just as it came.
        unsafe { DefSubclassProc(window, message, w, l) }
    }

    fn answer(picture: &RgbaImage) -> Option<SHDRAGIMAGE> {
        let (wide, high) = (i32::try_from(picture.width()).ok()?, i32::try_from(picture.height()).ok()?);
        Some(SHDRAGIMAGE {
            sizeDragImage: SIZE { cx: wide, cy: high },
            // The pointer stays clear of the picture, so that people see where they let go.
            ptOffset: POINT { x: wide / 2, y: high - high / 6 },
            hbmpDragImage: bitmap(picture, wide, high)?,
            crColorKey: NO_COLOR,
        })
    }

    /// It belongs to Windows as soon as Windows has got it.
    fn bitmap(picture: &RgbaImage, wide: i32, high: i32) -> Option<HBITMAP> {
        let about = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: wide,
                // From the top down.
                biHeight: -high,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        // SAFETY: Windows makes room for as many pixels as `about` says, four bytes each, and that is just as many as
        // the picture has.
        #[allow(unsafe_code)]
        unsafe {
            let made = CreateDIBSection(None, &raw const about, DIB_RGB_COLORS, &raw mut pixels, None, 0);
            let made = made.inspect_err(|error| tracing::warn!(%error, "no picture for what is dragged")).ok()?;
            if pixels.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(picture.as_ptr(), pixels.cast(), picture.len());
            Some(made)
        }
    }
}

#[cfg(test)]
mod tests {
    use image::{Frame, RgbaImage};

    use super::*;

    #[test]
    fn is_as_large_as_it_looks_and_round() {
        let whole = RgbaImage::from_pixel(160, 80, image::Rgba([200, 100, 50, 255]));
        let drawn = draw(&RenderImage::new(vec![Frame::new(whole)]), 1.5).unwrap();
        assert_eq!(drawn.dimensions(), (168, 84));
        assert_eq!(drawn.get_pixel(84, 42).0, [200, 100, 50, 255]);
        assert_eq!(drawn.get_pixel(0, 0).0, [0; 4]);
        let edge = drawn.pixels().find(|pixel| (1..255).contains(&pixel.0[3])).unwrap();
        assert!(edge.0[0] < 200, "a color is never stronger than its pixel");
    }
}
