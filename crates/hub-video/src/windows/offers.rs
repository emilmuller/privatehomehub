//! What there is to share: the screens, and the windows of other apps. People choose by what is on them, so each has a
//! small picture.

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
                DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, GetMonitorInfoW, HALFTONE, HBITMAP, HDC, HGDIOBJ,
                HMONITOR, MONITORINFO, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
            },
        },
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        UI::WindowsAndMessaging::{
            EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
            IsIconic, IsWindow, IsWindowVisible, WS_EX_TOOLWINDOW,
        },
    },
    core::BOOL,
};

use crate::{Image, Offer};

/// Also shows what the graphics card draws in a window. The headers of Windows call it `PW_RENDERFULLCONTENT`.
const EVERYTHING: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
/// In front of the number of a window. Screens go by the name that Windows gives them.
const WINDOW: &str = "window:";

/// A screen or a window, as Windows knows it.
pub enum Source {
    Monitor(HMONITOR),
    Window(HWND),
}

/// `None` if it is gone.
pub fn find(id: &str) -> Option<Source> {
    if let Some(number) = id.strip_prefix(WINDOW) {
        let window = HWND(number.parse::<isize>().ok()? as *mut c_void);
        // SAFETY: Windows only looks the number up.
        return unsafe { IsWindow(Some(window)) }.as_bool().then_some(Source::Window(window));
    }
    let monitor = monitors().into_iter().find(|monitor| about(*monitor).is_some_and(|(name, _)| name == id));
    monitor.map(Source::Monitor)
}

/// All screens of the computer, and all windows that people can see on them, the one in front first.
pub fn offers() -> Vec<Offer> {
    let screens = monitors().into_iter().filter_map(about).enumerate();
    let screens = screens.map(|(n, (id, _))| Offer { id, name: format!("Screen {}", n + 1), is_window: false });
    let windows = windows().into_iter().filter_map(|window| {
        let id = format!("{WINDOW}{}", window.0 as isize);
        Some(Offer { id, name: title(window)?, is_window: true })
    });
    screens.chain(windows).collect()
}

/// What can be seen there at the moment, no larger than this. It stays on this computer, and Windows does not show a
/// border for it, as it does for what others can see.
pub fn glimpse(id: &str, width: u32, height: u32) -> Option<Image> {
    match find(id)? {
        Source::Monitor(monitor) => {
            let (_, place) = about(monitor)?;
            // SAFETY: the screen is given back right away.
            unsafe {
                let screen = GetDC(None);
                let taken = shrunk(screen, place, width, height);
                ReleaseDC(None, screen);
                taken
            }
        }
        Source::Window(window) => {
            let (mut whole, mut seen) = (RECT::default(), RECT::default());
            // SAFETY: both only fill in the rectangles, whose size is given.
            unsafe {
                GetWindowRect(window, &raw mut whole).ok()?;
                let size = size_of::<RECT>() as u32;
                if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut seen).cast(), size).is_err() {
                    seen = whole;
                }
            }
            // A window has an edge around it that nobody sees, for its shadow and for pulling at it.
            let inside = RECT {
                left: seen.left - whole.left,
                top: seen.top - whole.top,
                right: seen.right - whole.left,
                bottom: seen.bottom - whole.top,
            };
            let canvas = Canvas::new(whole.right - whole.left, whole.bottom - whole.top)?;
            // SAFETY: the canvas is as large as the window.
            unsafe { PrintWindow(window, canvas.context, EVERYTHING) }.as_bool().then_some(())?;
            shrunk(canvas.context, inside, width, height)
        }
    }
}

fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn found(monitor: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> BOOL {
        // SAFETY: `all` is the list below, which lives until every monitor was reported.
        unsafe { (*(all.0 as *mut Vec<HMONITOR>)).push(monitor) };
        true.into()
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    // SAFETY: the list lives longer than the call.
    unsafe {
        _ = EnumDisplayMonitors(None, None, Some(found), LPARAM(&raw mut all as isize));
    }
    all
}

/// The name of a screen, and where it is among the others.
fn about(monitor: HMONITOR) -> Option<(String, RECT)> {
    let mut about = MONITORINFOEXW::default();
    about.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: the size says that there is room for the name.
    unsafe { GetMonitorInfoW(monitor, (&raw mut about).cast::<MONITORINFO>()) }.as_bool().then(|| {
        let text = String::from_utf16_lossy(&about.szDevice);
        (text.trim_end_matches('\0').to_owned(), about.monitorInfo.rcMonitor)
    })
}

/// The windows that people would name if somebody asked them what is open.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn found(window: HWND, all: LPARAM) -> BOOL {
        // SAFETY: `all` is the list below, which lives until every window was reported.
        unsafe { (*(all.0 as *mut Vec<HWND>)).push(window) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the list lives longer than the call.
    unsafe {
        _ = EnumWindows(Some(found), LPARAM(&raw mut all as isize));
    }
    all.retain(|window| is_open(*window));
    all
}

fn is_open(window: HWND) -> bool {
    // SAFETY: plain questions about a window. One that is gone by now gives the answers of one that nobody sees.
    unsafe {
        let is_tool = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        let is_its_own = GetAncestor(window, GA_ROOTOWNER) == window;
        let mut cloaked = 0_u32;
        let size = size_of::<u32>() as u32;
        // Apps that sleep and windows on another desktop count as visible, but nobody can see them.
        _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size);
        let is_seen = IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() && cloaked == 0;
        is_seen && is_its_own && !is_tool
    }
}

fn title(window: HWND) -> Option<String> {
    let mut text = [0; 256];
    // SAFETY: Windows writes no more than fits.
    let length = unsafe { GetWindowTextW(window, &mut text) } as usize;
    let title = String::from_utf16_lossy(&text[..length]);
    // The desktop itself is a window of Explorer that nobody opened.
    (!title.trim().is_empty() && title != "Program Manager").then_some(title)
}

/// Something to draw on, in memory.
struct Canvas {
    context: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *const u8,
    width: u32,
    height: u32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Option<Self> {
        // Nothing on a screen is larger than this, and a window may report nonsense while it opens.
        if !(1..=16_384).contains(&width) || !(1..=16_384).contains(&height) {
            return None;
        }
        let about = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // The first row is at the top.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels: *mut c_void = std::ptr::null_mut();
        // SAFETY: what is made here is given back when the canvas is dropped, and before that if something fails.
        unsafe {
            let context = CreateCompatibleDC(None);
            let Ok(bitmap) =
                CreateDIBSection(Some(context), &raw const about, DIB_RGB_COLORS, &raw mut pixels, None, 0)
            else {
                _ = DeleteDC(context);
                return None;
            };
            let before = SelectObject(context, bitmap.into());
            let (width, height) = (width as u32, height as u32);
            Some(Self { context, bitmap, before, pixels: pixels.cast(), width, height })
        }
    }

    fn image(&self) -> Image {
        let size = self.width as usize * self.height as usize * 4;
        // SAFETY: the bitmap has four bytes for each pixel, and Windows is done with drawing after a flush.
        let mut data = unsafe {
            _ = windows::Win32::Graphics::Gdi::GdiFlush();
            std::slice::from_raw_parts(self.pixels, size).to_vec()
        };
        // This kind of drawing knows nothing of opacity.
        data.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
        Image { width: self.width, height: self.height, data }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: all of it was made in `new`, and is not used any more.
        unsafe {
            SelectObject(self.context, self.before);
            _ = DeleteObject(self.bitmap.into());
            _ = DeleteDC(self.context);
        }
    }
}

/// A part of something, no larger than this.
fn shrunk(from: HDC, part: RECT, width: u32, height: u32) -> Option<Image> {
    let (wide, high) = (part.right - part.left, part.bottom - part.top);
    if wide <= 0 || high <= 0 {
        return None;
    }
    let zoom = f64::min(f64::from(width) / f64::from(wide), f64::from(height) / f64::from(high)).min(1.);
    let small = |length: i32| ((f64::from(length) * zoom).round() as i32).max(1);
    let canvas = Canvas::new(small(wide), small(high))?;
    let (onto, width, height) = (canvas.context, canvas.width as i32, canvas.height as i32);
    // SAFETY: plain drawing from one of them onto the other.
    let is_drawn = unsafe {
        if zoom < 1. {
            // Mixes all pixels instead of leaving most of them out.
            SetStretchBltMode(onto, HALFTONE);
            StretchBlt(onto, 0, 0, width, height, Some(from), part.left, part.top, wide, high, SRCCOPY).as_bool()
        } else {
            BitBlt(onto, 0, 0, width, height, Some(from), part.left, part.top, SRCCOPY).is_ok()
        }
    };
    is_drawn.then(|| canvas.image())
}
