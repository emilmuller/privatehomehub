//! What there is to share: the screens, and the windows of apps. People choose by what they see, so each has a small
//! picture.

use std::{
    collections::HashMap,
    ffi::c_void,
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
                DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW, HALFTONE, HBITMAP, HDC,
                HGDIOBJ, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow, ReleaseDC,
                SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
            },
        },
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
                MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::{
                EnumWindows, FindWindowExW, GW_OWNER, GWL_EXSTYLE, GetShellWindow, GetWindow, GetWindowLongPtrW,
                GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow,
                IsWindowVisible, SW_RESTORE, ShowWindowAsync, WINDOW_EX_STYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
            },
        },
    },
    core::{BOOL, w},
};

use crate::{Image, Offer};

/// Also shows what the graphics card draws in a window. The headers of Windows call it `PW_RENDERFULLCONTENT`.
const EVERYTHING: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
/// In front of the number of a window. Screens go by the name that Windows gives them.
const WINDOW: &str = "window:";
/// So long a minimized window may take to open again.
const UNFOLDS: Duration = Duration::from_secs(1);

/// A screen or a window, as Windows knows it.
pub enum Source {
    Monitor(HMONITOR),
    Window(HWND),
}

impl Source {
    /// `None` if it is gone.
    pub fn find(id: &str) -> Option<Self> {
        if let Some(number) = id.strip_prefix(WINDOW) {
            let window = HWND(number.parse::<isize>().ok()? as *mut c_void);
            // SAFETY: Windows only looks the number up.
            return unsafe { IsWindow(Some(window)) }.as_bool().then_some(Self::Window(window));
        }
        let is_it = |monitor: &HMONITOR| about(*monitor).is_some_and(|(name, _)| name == id);
        monitors().into_iter().find(is_it).map(Self::Monitor)
    }

    /// Nobody would see anything of a window that is minimized, so it opens again.
    pub fn unfold(&self) {
        let Self::Window(window) = *self else { return };
        // SAFETY: plain questions, and a request that does not wait for the window.
        let is_folded = || unsafe { IsIconic(window) }.as_bool();
        if is_folded() {
            _ = unsafe { ShowWindowAsync(window, SW_RESTORE) };
            let asked = Instant::now();
            while is_folded() && asked.elapsed() < UNFOLDS {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// All screens of the computer, and all windows that are open on it, the one in front first. `not` is a window that
/// should not be among them.
pub fn offers(not: Option<isize>) -> Vec<Offer> {
    let monitors: Vec<(String, RECT)> = monitors().into_iter().filter_map(about).collect();
    let is_only = monitors.len() == 1;
    let screens = monitors.into_iter().enumerate().map(|(n, (id, _))| {
        let name = if is_only { "Entire screen".into() } else { format!("Screen {}", n + 1) };
        Offer { id, name, is_window: false, program: None }
    });
    let sounds = Sounds::now();
    let (folded, open): (Vec<HWND>, Vec<HWND>) = windows()
        .into_iter()
        .filter(|window| Some(window.0 as isize) != not)
        // SAFETY: a plain question.
        .partition(|window| unsafe { IsIconic(*window) }.as_bool());
    let windows = open.into_iter().chain(folded).filter_map(|window| {
        let id = format!("{WINDOW}{}", window.0 as isize);
        Some(Offer { id, name: title(window)?, is_window: true, program: sounds.of(window) })
    });
    screens.chain(windows).collect()
}

/// What can be seen there at the moment, no larger than this. It stays on this computer, so Windows draws no border
/// around it, as it does around what others can see. `None` if it shows nothing, such as a window that is minimized.
pub fn glimpse(id: &str, width: u32, height: u32) -> Option<Image> {
    let _real = RealPixels::begin();
    match Source::find(id)? {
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
            // SAFETY: plain questions about a window. Those that fill in something get its size.
            let zoom = unsafe {
                // It has to draw itself for this, and one that hangs would never be done.
                if IsIconic(window).as_bool() || IsHungAppWindow(window).as_bool() {
                    return None;
                }
                GetWindowRect(window, &raw mut whole).ok()?;
                let size = size_of::<RECT>() as u32;
                if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut seen).cast(), size).is_err() {
                    seen = whole;
                }
                // Old programs draw themselves small, and Windows makes them as large as everything else.
                let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
                let (mut across, mut down) = (0, 0);
                GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut across, &raw mut down).ok()?;
                f64::from(GetDpiForWindow(window)) / f64::from(across.max(1))
            };
            let zoomed = |length: i32| (f64::from(length) * zoom).round() as i32;
            // A window has an edge around it that nobody sees, for its shadow and for pulling at it.
            let inside = RECT {
                left: zoomed(seen.left - whole.left),
                top: zoomed(seen.top - whole.top),
                right: zoomed(seen.right - whole.left),
                bottom: zoomed(seen.bottom - whole.top),
            };
            let canvas = Canvas::new(zoomed(whole.right - whole.left), zoomed(whole.bottom - whole.top))?;
            // SAFETY: the canvas is as large as the window.
            unsafe { PrintWindow(window, canvas.context, EVERYTHING) }.as_bool().then_some(())?;
            shrunk(canvas.context, inside, width, height)
        }
    }
}

/// Windows tells old programs smaller sizes than the real ones, but not everywhere. For as long as this exists, all
/// sizes on this thread are real, whatever program this is part of.
struct RealPixels(DPI_AWARENESS_CONTEXT);

impl RealPixels {
    fn begin() -> Self {
        // SAFETY: only changes how this thread counts, until `drop` changes it back.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for RealPixels {
    fn drop(&mut self) {
        // SAFETY: gives back what Windows returned in `begin`.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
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

/// Goes by what Windows puts on the taskbar.
fn is_open(window: HWND) -> bool {
    // SAFETY: plain questions about a window. One that is gone by now gives the answers of one that nobody sees.
    unsafe {
        let mut cloaked = 0_u32;
        let size = size_of::<u32>() as u32;
        // Apps that sleep and windows on another desktop count as visible, but nobody can see them.
        _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size);
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        // A dialog belongs to the window it came from. Some apps have an owner that nobody ever sees.
        let has_owner =
            GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.is_invalid() && IsWindowVisible(owner).as_bool());
        let is_own = style.contains(WS_EX_APPWINDOW) || !has_owner && !style.contains(WS_EX_TOOLWINDOW);
        IsWindowVisible(window).as_bool() && cloaked == 0 && is_own && window != GetShellWindow()
    }
}

fn title(window: HWND) -> Option<String> {
    let mut text = [0; 256];
    // SAFETY: Windows writes no more than fits.
    let length = unsafe { GetWindowTextW(window, &mut text) } as usize;
    let title = String::from_utf16_lossy(&text[..length]);
    (!title.trim().is_empty()).then_some(title)
}

fn process(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: Windows only fills in the number, or leaves it at zero.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut process)) };
    process
}

/// Whose sound others may hear. Windows records a program together with all those that it started. For the window of a
/// folder that would be every program that somebody started from the desktop, this one included, and then people in a
/// call would hear themselves.
struct Sounds {
    /// This program, whatever started it, and the desktop. Each window of a folder can be a process of its own.
    not: Vec<u32>,
}

impl Sounds {
    fn now() -> Self {
        // SAFETY: a plain question.
        let desktop = process(unsafe { GetShellWindow() });
        let running = running();
        let mut not = lineage(std::process::id(), &running);
        if let Some(desktop) = running.get(&desktop) {
            not.extend(running.iter().filter(|(_, it)| it.program == desktop.program).map(|(process, _)| *process));
        }
        Self { not }
    }

    fn of(&self, window: HWND) -> Option<u32> {
        let frame = process(window);
        // Apps from the store have a frame that belongs to Windows, with the window of the app inside.
        // SAFETY: only looks for it.
        let inside = unsafe { FindWindowExW(Some(window), None, w!("Windows.UI.Core.CoreWindow"), None) };
        let program = inside.map(process).ok().filter(|program| *program != 0).unwrap_or(frame);
        (program != 0 && !self.not.contains(&program)).then_some(program)
    }
}

struct Running {
    /// The name of its file.
    program: [u16; 260],
    /// The process that started it.
    parent: u32,
}

/// All processes, by number.
fn running() -> HashMap<u32, Running> {
    let mut running = HashMap::new();
    // SAFETY: the entry says how large it is, and the list is given back at the end.
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return running };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut next = Process32FirstW(all, &raw mut entry);
        while next.is_ok() {
            // Windows leaves something of the last name behind the end of a shorter one.
            let mut program = entry.szExeFile;
            let end = program.iter().position(|it| *it == 0).unwrap_or(program.len());
            program[end..].fill(0);
            running.insert(entry.th32ProcessID, Running { program, parent: entry.th32ParentProcessID });
            next = Process32NextW(all, &raw mut entry);
        }
        _ = CloseHandle(all);
    }
    running
}

/// A process, the one that started it, and so on. Windows gives numbers out again, so this may go around in a circle.
fn lineage(process: u32, running: &HashMap<u32, Running>) -> Vec<u32> {
    let mut all = vec![process];
    while let Some(Running { parent, .. }) = all.last().and_then(|last| running.get(last))
        && !all.contains(parent)
    {
        all.push(*parent);
    }
    all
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
            _ = GdiFlush();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_whatever_started_a_program() {
        let running = [(4, 3), (3, 2), (2, 1), (7, 3), (8, 9), (9, 8)];
        let running = running.map(|(process, parent)| (process, Running { program: [0; 260], parent })).into();
        assert_eq!(lineage(4, &running), [4, 3, 2, 1]);
        assert_eq!(lineage(8, &running), [8, 9]);
    }
}
