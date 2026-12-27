//! The level of the desktop and its wallpaper on Windows 11.
#![allow(unsafe_code)]

use std::{cell::RefCell, collections::HashMap, env, thread};

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::{DisplayId, Window};
use image::{Rgba, RgbaImage, imageops};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            ClientToScreen, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
        },
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            Registry::{
                HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RegNotifyChangeKeyValue, RegOpenKeyExW,
            },
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook},
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            Shell::{
                DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE,
                DefSubclassProc, DesktopWallpaper, IDesktopWallpaper, RemoveWindowSubclass, SetWindowSubclass,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, PWSTR, Result, w},
};

use super::{Place, Told, Wallpaper};
use crate::window::native;

const SUBCLASS: usize = 0x6465_736b;
/// In milliseconds.
const LOOK_AGAIN: u32 = 1000;

thread_local! {
    static ALL: RefCell<HashMap<isize, Known>> = RefCell::default();
}

/// A window on the desktop.
struct Known {
    tell: UnboundedSender<Told>,
    /// It is in front of everything because the desktop is.
    in_front: bool,
    press: Option<Press>,
}

/// The mouse went down on it.
#[derive(Clone, Copy)]
struct Press {
    at: POINT,
    /// Where on the window that was, from 0 to 1.
    share: (f64, f64),
    /// Whether nothing in the window needs the mouse for itself, see [`lets_drag`].
    is_free: bool,
    is_drag: bool,
}

fn is_ours(window: HWND) -> bool {
    ALL.with_borrow(|all| all.contains_key(&(window.0 as isize)))
}

fn is_in_front(window: HWND) -> bool {
    ALL.with_borrow(|all| all.get(&(window.0 as isize)).is_some_and(|known| known.in_front))
}

/// The picture that is there in place of the wallpaper, for trying out how things look over it.
fn tried_out() -> Option<std::ffi::OsString> {
    env::var_os("HUB_WALLPAPER")
}

/// Puts a window onto the desktop, where it stays.
pub fn stand(window: &Window, tell: UnboundedSender<Told>) -> Result<()> {
    let Some(window) = native(window) else { return Ok(()) };
    // SAFETY: the window is open, and all of this happens on its thread.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let wanted = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
        SetWindowLongPtrW(window, GWL_EXSTYLE, (style | wanted) & !(WS_EX_APPWINDOW.0 as isize));
        SetWindowSubclass(window, Some(listen), SUBCLASS, 0).ok()?;
    }
    let is_first = ALL.with_borrow_mut(|all| {
        all.insert(window.0 as isize, Known { tell, in_front: false, press: None });
        all.len() == 1
    });
    if is_first {
        // SAFETY: the function is there as long as the program is. The hook goes with the thread.
        unsafe {
            let (event, outside) = (EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT);
            SetWinEventHook(event, event, None, Some(on_other_in_front), 0, 0, outside);
        }
    }
    // Windows doesn't tell about every way in which the desktop comes and goes.
    // SAFETY: goes with the window.
    unsafe { SetTimer(Some(window), SUBCLASS, LOOK_AGAIN, None) };
    arrange(window);
    Ok(())
}

/// Puts a window to its place in the order. "Show desktop" brings the desktop in front of all windows, and then what
/// belongs to it has to come along.
fn arrange(window: HWND) {
    if tried_out().is_some() {
        return;
    }
    let is_covered = is_desktop_before(window);
    let was_in_front = is_in_front(window);
    // SAFETY: only asks.
    let used = unsafe { GetForegroundWindow() };
    // What is on the desktop belongs to it, also while a menu of it is open.
    let is_desktop_used = is_desktop(used) || is_ours(used);
    let in_front = is_covered || (was_in_front && is_desktop_used);
    ALL.with_borrow_mut(|all| {
        if let Some(known) = all.get_mut(&(window.0 as isize)) {
            known.in_front = in_front;
        }
    });
    // Most of the time it is there already.
    if !in_front && !was_in_front && is_last_before_desktop(window) {
        return;
    }
    let place = match in_front {
        // It is in its place, before the desktop and behind the taskbar.
        true if !is_covered => return,
        true => last_on_top(window).unwrap_or(HWND_TOPMOST),
        false => HWND_BOTTOM,
    };
    let nothing_else = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    // SAFETY: only its order changes.
    if let Err(error) = unsafe { SetWindowPos(window, Some(place), 0, 0, 0, 0, nothing_else) } {
        tracing::warn!(%error, "a window doesn't stay on the desktop");
    }
}

/// The window that the icons are in. It is `Progman` or a `WorkerW`, depending on the version of Windows, and another one
/// after Explorer has started again.
fn is_desktop(window: HWND) -> bool {
    // SAFETY: only asks.
    unsafe { FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None) }.is_ok_and(|icons| !icons.is_invalid())
}

/// The last of the windows that stay on top, such as the taskbar.
fn last_on_top(window: HWND) -> Option<HWND> {
    // SAFETY: only asks.
    let first = unsafe { GetTopWindow(None) }.ok();
    let next = |window: &HWND| unsafe { GetWindow(*window, GW_HWNDNEXT) }.ok();
    let is_on_top = |other: &HWND| unsafe { GetWindowLongPtrW(*other, GWL_EXSTYLE) } & WS_EX_TOPMOST.0 as isize != 0;
    std::iter::successors(first, next).take(4096).take_while(is_on_top).filter(|other| *other != window).last()
}

fn is_desktop_before(window: HWND) -> bool {
    // SAFETY: only asks. The order can change in between, so this ends after a while in any case.
    let first = unsafe { GetTopWindow(None) }.ok();
    let next = |window: &HWND| unsafe { GetWindow(*window, GW_HWNDNEXT) }.ok();
    let before = std::iter::successors(first, next).take(4096).take_while(|other| *other != window);
    // SAFETY: only asks.
    before.into_iter().any(|other| unsafe { IsWindowVisible(other) }.as_bool() && is_desktop(other))
}

/// Whether nothing but others of ours is between a window and the desktop.
fn is_last_before_desktop(window: HWND) -> bool {
    // SAFETY: only asks.
    let next = |window: &HWND| unsafe { GetWindow(*window, GW_HWNDNEXT) }.ok();
    let is_seen = |other: &HWND| unsafe { IsWindowVisible(*other) }.as_bool();
    let mut after =
        std::iter::successors(next(&window), next).take(4096).filter(|other| is_seen(other) && !is_ours(*other));
    after.next().is_none_or(is_desktop)
}

unsafe extern "system" fn on_other_in_front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let all: Vec<_> = ALL.with_borrow(|all| all.keys().copied().collect());
    all.into_iter().for_each(|window| arrange(HWND(window as *mut _)));
}

fn tell(window: HWND, told: Told) {
    ALL.with_borrow(|all| {
        if let Some(known) = all.get(&(window.0 as isize)) {
            let _ = known.tell.unbounded_send(told);
        }
    });
}

/// Where the mouse is on all screens, from what comes with a message about it.
fn mouse(window: HWND, l: LPARAM) -> POINT {
    let mut at = POINT { x: i32::from(l.0 as i16), y: i32::from((l.0 >> 16) as i16) };
    // SAFETY: only calculates.
    let _ = unsafe { ClientToScreen(window, &mut at) };
    at
}

fn press_of(window: HWND) -> Option<Press> {
    ALL.with_borrow(|all| all.get(&(window.0 as isize))?.press)
}

fn set_press(window: HWND, press: Option<Press>) {
    ALL.with_borrow_mut(|all| {
        if let Some(known) = all.get_mut(&(window.0 as isize)) {
            known.press = press;
        }
    });
}

/// The mouse went down where nothing else needs it, so it drags the window from now on.
pub fn lets_drag(window: isize) {
    let window = HWND(window as *mut _);
    if let Some(press) = press_of(window) {
        set_press(window, Some(Press { is_free: true, ..press }));
    }
}

/// Whether the mouse drags the window, and has gone far enough for that.
fn drags(window: HWND, l: LPARAM) -> bool {
    let press = press_of(window).filter(|press| press.is_free);
    let (Some(press), Some(seen)) = (press, seen_place(window.0 as isize)) else { return false };
    let now = mouse(window, l);
    // SAFETY: only asks.
    let [far_x, far_y] = [SM_CXDRAG, SM_CYDRAG].map(|far| unsafe { GetSystemMetrics(far) }.max(4));
    if !press.is_drag && (now.x - press.at.x).abs() < far_x && (now.y - press.at.y).abs() < far_y {
        return false;
    }
    if !press.is_drag {
        // What is in the window hears that the button was let go somewhere else. So it was no click, and nothing looks
        // pressed while somebody drags it.
        set_press(window, None);
        // SAFETY: the message goes on like all others, and the mouse stays with this window.
        unsafe {
            DefSubclassProc(window, WM_LBUTTONUP, WPARAM(0), LPARAM(0x8001_8001_u32 as i32 as isize));
            SetCapture(window);
        }
    }
    set_press(window, Some(Press { is_drag: true, ..press }));
    let along = |at: i32, share: f64, length: i32| at - (share * f64::from(length)).round() as i32;
    tell(window, Told::Moved(along(now.x, press.share.0, seen.width), along(now.y, press.share.1, seen.height)));
    true
}

unsafe extern "system" fn listen(window: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    match message {
        WM_WINDOWPOSCHANGING if tried_out().is_none() => {
            // SAFETY: that is what comes with this message.
            let wanted = unsafe { &mut *(l.0 as *mut WINDOWPOS) };
            // Nobody else may bring it forward, also not with a click.
            if !is_in_front(window) && !wanted.flags.contains(SWP_NOZORDER) {
                wanted.hwndInsertAfter = HWND_BOTTOM;
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let at = mouse(window, l);
            let share = |at: i32, start: i32, length: i32| f64::from(at - start) / f64::from(length.max(1));
            let press = seen_place(window.0 as isize).map(|seen| Press {
                at,
                share: (share(at.x, seen.left, seen.width), share(at.y, seen.top, seen.height)),
                is_free: false,
                is_drag: false,
            });
            set_press(window, press);
        }
        WM_MOUSEMOVE if drags(window, l) => return LRESULT(0),
        WM_LBUTTONUP if press_of(window).is_some_and(|press| press.is_drag) => {
            drags(window, l);
            set_press(window, None);
            tell(window, Told::Dropped);
            // SAFETY: it was taken when the drag began.
            if let Err(error) = unsafe { ReleaseCapture() } {
                tracing::warn!(%error, "a widget keeps the mouse");
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => set_press(window, None),
        WM_CAPTURECHANGED => {
            // Something else took the mouse, such as a dialog.
            if press_of(window).is_some_and(|press| press.is_drag) {
                tell(window, Told::Dropped);
            }
            set_press(window, None);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => tell(window, Told::Screens),
        WM_SYSCOLORCHANGE => tell(window, Told::Wallpaper),
        WM_SETTINGCHANGE if w.0 == SPI_SETDESKWALLPAPER.0 as usize => tell(window, Told::Wallpaper),
        WM_TIMER if w.0 == SUBCLASS => {
            arrange(window);
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            ALL.with_borrow_mut(|all| all.remove(&(window.0 as isize)));
            // SAFETY: takes away what `stand` has added.
            let _ = unsafe { RemoveWindowSubclass(window, Some(listen), SUBCLASS) };
        }
        // Explorer has started again, with a new desktop.
        message if message == is_taskbar_back() => arrange(window),
        _ => {}
    }
    // SAFETY: everything else goes on.
    unsafe { DefSubclassProc(window, message, w, l) }
}

/// What Explorer tells all windows when it has started.
fn is_taskbar_back() -> u32 {
    use std::sync::LazyLock;
    // SAFETY: the name is a text that never goes.
    static MESSAGE: LazyLock<u32> = LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    *MESSAGE
}

impl From<RECT> for Place {
    fn from(it: RECT) -> Self {
        Self { left: it.left, top: it.top, width: it.right - it.left, height: it.bottom - it.top }
    }
}

/// Where what one sees of a window is. Windows counts borders that nobody sees as a part of it, and this doesn't.
pub fn seen_place(window: isize) -> Option<Place> {
    let window = HWND(window as *mut _);
    let (mut inside, mut corner) = (RECT::default(), POINT::default());
    // SAFETY: only asks.
    unsafe {
        GetClientRect(window, &mut inside).ok()?;
        ClientToScreen(window, &mut corner).ok().ok()?;
    }
    Some(Place { left: corner.x, top: corner.y, width: inside.right, height: inside.bottom })
}

/// Puts what one sees of a window here.
pub fn put(number: isize, to: Place) {
    let window = HWND(number as *mut _);
    let once = || -> Option<()> {
        let seen = seen_place(number)?;
        if seen == to {
            return None;
        }
        let mut whole = RECT::default();
        let nothing_else = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let is_same_size = (seen.width, seen.height) == (to.width, to.height);
        let how = if is_same_size { nothing_else | SWP_NOSIZE } else { nothing_else };
        // SAFETY: only its place changes.
        let done = unsafe {
            GetWindowRect(window, &mut whole).and_then(|()| {
                let whole = Place::from(whole);
                let (left, top) = (to.left + whole.left - seen.left, to.top + whole.top - seen.top);
                let (width, height) = (to.width + whole.width - seen.width, to.height + whole.height - seen.height);
                SetWindowPos(window, None, left, top, width, height, how)
            })
        };
        done.inspect_err(|error| tracing::warn!(%error, "a window on the desktop doesn't move")).ok()
    };
    // SAFETY: only asks.
    let unit = || unsafe { GetDpiForWindow(window) };
    let before = unit();
    once();
    // On a screen with another scale, Windows changes the size of it once more.
    if unit() != before {
        once();
    }
}

/// Where a screen is, and how many of its pixels are one of ours.
pub fn screen_of(display: DisplayId) -> Option<(Place, f32)> {
    let screen = HMONITOR(u64::from(display) as *mut _);
    let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut across, mut down) = (0, 0);
    // SAFETY: only asks, and Windows says so if there is no such screen.
    unsafe {
        GetMonitorInfoW(screen, &mut about).ok().ok()?;
        GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut across, &mut down).ok()?;
    }
    Some((about.rcMonitor.into(), across as f32 / USER_DEFAULT_SCREEN_DPI as f32))
}

/// The screen that is nearest to the middle of this.
pub fn screen_near(place: Place) -> Option<DisplayId> {
    let middle = POINT { x: place.left + place.width / 2, y: place.top + place.height / 2 };
    // SAFETY: only asks.
    let screen = unsafe { MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST) };
    (!screen.is_invalid()).then(|| DisplayId::new(screen.0 as u64))
}

/// What Windows shows on each screen. Reads and scales large pictures, so it needs a thread of its own.
pub fn wallpapers(_: &[Place]) -> Result<Vec<Wallpaper>> {
    if is_wallpaper_live() {
        tracing::warn!("another program draws the wallpaper, and the windows on it show the one of Windows");
    }
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: goes with the one that began it.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: on a thread of its own, and everything that Windows gives out is freed where it is taken.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _com = Com;
        let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let how = desktop.GetPosition()?;
        let color = desktop.GetBackgroundColor()?;
        let mut screens = Vec::new();
        for index in 0..desktop.GetMonitorDevicePathCount()? {
            let name = desktop.GetMonitorDevicePathAt(index)?;
            // One that was there before and is not connected any more has no place.
            let about = desktop.GetMonitorRECT(PCWSTR(name.0)).and_then(|screen| {
                let picture = desktop.GetWallpaper(PCWSTR(name.0))?;
                Ok((Place::from(screen), taken(picture)))
            });
            CoTaskMemFree(Some(name.0.cast()));
            if let Ok((screen, picture)) = about
                && screen.width > 0
            {
                screens.push((screen, picture));
            }
        }
        let whole = screens.iter().map(|(screen, _)| *screen).reduce(together);
        let draw = |(screen, path): (Place, String)| {
            let picture =
                image::open(tried_out().unwrap_or_else(|| path.into())).ok().map(|picture| picture.into_rgba8());
            Wallpaper::new(screen, &drawn(picture, how, color, screen, whole.unwrap_or(screen)))
        };
        Ok(screens.into_iter().map(draw).collect())
    }
}

/// # Safety
/// The text has to come from Windows, and nobody else may use it after this.
unsafe fn taken(text: PWSTR) -> String {
    // SAFETY: that is what this asks for.
    unsafe {
        let words = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        words
    }
}

fn together(one: Place, other: Place) -> Place {
    let (left, top) = (one.left.min(other.left), one.top.min(other.top));
    let right = (one.left + one.width).max(other.left + other.width);
    let bottom = (one.top + one.height).max(other.top + other.height);
    Place { left, top, width: right - left, height: bottom - top }
}

/// How large a picture gets and where it begins, on a screen or on all of them together.
fn fitted(how: DESKTOP_WALLPAPER_POSITION, picture: (u32, u32), room: (i32, i32)) -> (u32, u32, i64, i64) {
    let (wide, high) = (f64::from(picture.0), f64::from(picture.1));
    let (across, down) = (f64::from(room.0) / wide, f64::from(room.1) / high);
    let (x, y) = match how {
        DWPOS_CENTER | DWPOS_TILE => (1., 1.),
        DWPOS_STRETCH => (across, down),
        DWPOS_FIT => (across.min(down), across.min(down)),
        // Filled, also over all screens.
        _ => (across.max(down), across.max(down)),
    };
    let (width, height) = ((wide * x).round().max(1.), (high * y).round().max(1.));
    let (left, top) = if how == DWPOS_TILE {
        (0., 0.)
    } else {
        ((f64::from(room.0) - width) / 2., (f64::from(room.1) - height) / 2.)
    };
    (width as u32, height as u32, left.round() as i64, top.round() as i64)
}

/// Draws one screen, in the order of colors that the renderer wants.
fn drawn(
    picture: Option<RgbaImage>,
    how: DESKTOP_WALLPAPER_POSITION,
    COLORREF(color): COLORREF,
    screen: Place,
    whole: Place,
) -> RgbaImage {
    let [red, green, blue, _] = color.to_le_bytes();
    let mut drawn = RgbaImage::from_pixel(screen.width as u32, screen.height as u32, Rgba([red, green, blue, 255]));
    if let Some(picture) = picture {
        let room = if how == DWPOS_SPAN { whole } else { screen };
        let (width, height, left, top) = fitted(how, picture.dimensions(), (room.width, room.height));
        let (left, top) = (left + i64::from(room.left - screen.left), top + i64::from(room.top - screen.top));
        let picture = match picture.dimensions() == (width, height) {
            true => picture,
            false => imageops::resize(&picture, width, height, imageops::FilterType::CatmullRom),
        };
        if how == DWPOS_TILE {
            imageops::tile(&mut drawn, &picture);
        } else {
            imageops::overlay(&mut drawn, &picture, left, top);
        }
    }
    drawn.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    drawn
}

/// Calls this each time Windows notes another wallpaper, whoever has chosen it: a person, a slideshow or Spotlight. It
/// can come more than once for each. Ends when it returns false.
pub fn on_other_wallpaper(mut then: impl FnMut() -> bool + Send + 'static) -> std::io::Result<()> {
    let wait = move || {
        let mut key = Default::default();
        // SAFETY: the key is only used here, and stays open for as long as this waits.
        unsafe {
            let open = RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Control Panel\Desktop"), None, KEY_NOTIFY, &mut key);
            if let Err(error) = open.ok() {
                return tracing::warn!(%error, "nobody hears about another wallpaper");
            }
            while RegNotifyChangeKeyValue(key, true, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_ok() && then() {}
        }
    };
    thread::Builder::new().name("wallpaper".into()).spawn(wait).map(drop)
}

/// The window that Explorer has for a wallpaper, where it is not a part of the one with the icons.
fn is_behind_icons(window: HWND) -> bool {
    let mut name = [0; 16];
    // SAFETY: writes no more than there is room for.
    let length = unsafe { GetClassNameW(window, &mut name) };
    String::from_utf16_lossy(&name[..length as usize]) == "WorkerW"
}

/// Whether another program draws the wallpaper. Those put a window of theirs between the wallpaper of Windows and the
/// icons.
fn is_wallpaper_live() -> bool {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: only asks, and `found` is what is given below.
        unsafe {
            let (mut whose, mut shell) = (0, 0);
            GetWindowThreadProcessId(window, Some(&mut whose));
            GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell));
            let mut place = RECT::default();
            let _ = GetWindowRect(window, &mut place);
            let place = Place::from(place);
            let is_large = place.width > 600 && place.height > 400;
            if whose != shell && is_large && IsWindowVisible(window).as_bool() {
                *(found.0 as *mut bool) = true;
                return false.into();
            }
        }
        true.into()
    }
    unsafe extern "system" fn look_in(window: HWND, found: LPARAM) -> BOOL {
        if is_desktop(window) || is_behind_icons(window) {
            // SAFETY: passes on what is given below.
            let _ = unsafe { EnumChildWindows(Some(window), Some(look), found) };
        }
        true.into()
    }
    let mut found = false;
    // SAFETY: both end before this does.
    let _ = unsafe { EnumWindows(Some(look_in), LPARAM(&raw mut found as isize)) };
    found
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Shell::DWPOS_FILL;

    use super::*;

    #[test]
    fn a_wallpaper_is_as_large_as_windows_makes_it() {
        assert_eq!(fitted(DWPOS_FILL, (2000, 1000), (1000, 600)), (1200, 600, -100, 0));
        assert_eq!(fitted(DWPOS_FIT, (2000, 1000), (1000, 600)), (1000, 500, 0, 50));
        assert_eq!(fitted(DWPOS_STRETCH, (2000, 1000), (1000, 600)), (1000, 600, 0, 0));
        assert_eq!(fitted(DWPOS_CENTER, (400, 200), (1000, 600)), (400, 200, 300, 200));
    }

    #[test]
    fn a_picture_over_all_screens_goes_on_from_one_to_the_next() {
        let left = Place { left: 0, top: 0, width: 4, height: 2 };
        let right = Place { left: 4, ..left };
        let picture = RgbaImage::from_fn(8, 2, |x, _| Rgba([x as u8 * 10, 0, 0, 255]));
        let on = |screen| drawn(Some(picture.clone()), DWPOS_SPAN, COLORREF(0), screen, together(left, right));
        // Red is where blue was.
        assert_eq!(on(left).get_pixel(3, 0).0[2], 30);
        assert_eq!(on(right).get_pixel(0, 0).0[2], 40);
    }
}
