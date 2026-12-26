//! The windows between the wallpaper of Windows and the icons, one for each screen.
//!
//! Since version 24H2, all of the desktop is one window, `Progman`, in which the icons lie over a wallpaper that is a
//! window of its own. There a wallpaper belongs right behind the icons. Before that, the icons were in one window and the
//! wallpaper was behind it in another one, a `WorkerW`, which is where a wallpaper belongs then.
//!
//! Explorer has the windows around ours, and waits for the thread that has them. So this thread only does what Windows
//! tells it, and never waits for the graphics card.
#![allow(unsafe_code)]

use std::{
    mem,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo},
        Graphics::Gdi::{
            EnumDisplayMonitors, HDC, HMONITOR, MapWindowPoints, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
            RedrawWindow,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Power::{GetSystemPowerStatus, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS},
            RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification},
            SystemServices::GUID_SESSION_DISPLAY_STATUS,
            Threading::GetCurrentThreadId,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            Shell::{
                QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, w},
};

use crate::covered::Part;

const NAME: PCWSTR = w!("HomeHubWallpaper");
/// How long it takes to come up in front of what was there, and to go.
const COMES: Duration = Duration::from_millis(900);
const GOES: Duration = Duration::from_millis(300);
/// Explorer needs a moment after the screens have changed.
const SETTLES: u32 = 400;
/// Windows doesn't tell everything that can happen to the desktop. In milliseconds.
const LOOK_AGAIN: u32 = 5000;
/// Nobody promises that Explorer answers. In milliseconds.
const PATIENCE: u32 = 1000;

/// What this thread is told.
pub enum Ask {
    /// Windows for all screens, which nobody sees yet.
    Open,
    /// Lets these come up in front of all others.
    Show(Vec<isize>),
    /// Lets them go. They are still there after that.
    Hide(Vec<isize>),
    /// Nothing may draw in them any more.
    Close(Vec<isize>),
    End,
}

/// What this thread tells.
pub enum Told {
    Opened(Vec<Pane>),
    /// These are there or gone, as asked.
    Done(Vec<isize>),
    /// The windows don't fit the screens any more, or are not there any more.
    Changed,
    /// Nobody can see the screens, or somebody can again.
    Away(bool),
}

/// A window on one screen.
#[derive(Debug, Clone, Copy)]
pub struct Pane {
    pub window: isize,
    pub place: Part,
}

/// The thread with the windows.
pub struct Desktop {
    asks: Sender<Ask>,
    thread: u32,
}

/// Messages to the thread itself.
const ASKED: u32 = WM_APP + 1;
const CHANGED: u32 = WM_APP + 2;
const LOCKED: u32 = WM_APP + 3;
const SCREENS_ON: u32 = WM_APP + 4;

/// Timers.
const LOOK: usize = 1;
const SETTLED: usize = 2;
const FADE: usize = 3;
const OPEN: usize = 4;

impl Desktop {
    pub fn begin(tell: impl Fn(Told) + Send + 'static) -> Result<Self> {
        let (asks, asked) = channel();
        let (ready, is_ready) = channel();
        thread::Builder::new().name("wallpaper".into()).spawn(move || {
            // SAFETY: asks and sets something about this thread only.
            let thread = unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                GetCurrentThreadId()
            };
            match helper() {
                Ok(helper) => {
                    let _ = ready.send(Ok(thread));
                    let mut windows = Windows {
                        helper,
                        tell: Box::new(tell),
                        open: Vec::new(),
                        fade: None,
                        is_locked: false,
                        is_dark: false,
                    };
                    windows.go_on(&asked);
                }
                Err(error) => drop(ready.send(Err(error))),
            }
        })?;
        Ok(Self { asks, thread: is_ready.recv().context("no thread for the wallpaper")?? })
    }

    pub fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
        // SAFETY: only leaves a message. If the thread is gone, so are its windows.
        let _ = unsafe { PostThreadMessageW(self.thread, ASKED, WPARAM(0), LPARAM(0)) };
    }
}

/// A window that nobody sees, and that hears what Windows tells everybody.
fn helper() -> Result<HWND> {
    // SAFETY: the names are texts that never go, and the function is there as long as the program is.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW { lpfnWndProc: Some(hear), hInstance: instance, lpszClassName: NAME, ..Default::default() };
        // It is there already the second time.
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            NAME,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let is_told = RegisterPowerSettingNotification(
            HANDLE(window.0),
            &GUID_SESSION_DISPLAY_STATUS,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        if let Err(error) = is_told.map(drop).and(WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION)) {
            tracing::warn!(%error, "the wallpaper doesn't hear when nobody is there");
        }
        SetTimer(Some(window), LOOK, LOOK_AGAIN, None);
        Ok(window)
    }
}

/// Hears for all windows here. Whatever needs more than an answer goes to the loop of the thread, because Windows can
/// call this in the middle of anything that the loop does.
unsafe extern "system" fn hear(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: only leaves a message for this thread.
    let note = |message, value: usize| unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), message, WPARAM(value), LPARAM(0));
    };
    match message {
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => note(CHANGED, 0),
        // Explorer has started again, with a new desktop.
        message if message == is_taskbar_back() => note(CHANGED, 0),
        WM_WTSSESSION_CHANGE => match w.0 as u32 {
            WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => note(LOCKED, 1),
            WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => note(LOCKED, 0),
            _ => {}
        },
        WM_POWERBROADCAST if w.0 as u32 == PBT_POWERSETTINGCHANGE && l.0 != 0 => {
            // SAFETY: that is what comes with this message, and only one setting was asked for, which is a number.
            let setting = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
            if setting.PowerSetting == GUID_SESSION_DISPLAY_STATUS {
                note(SCREENS_ON, usize::from(setting.Data[0]));
            }
        }
        // The mouse is for what lies over and under it.
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        // The graphics card fills it.
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    // SAFETY: passes on what has come.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// What Explorer tells all windows when it has started.
fn is_taskbar_back() -> u32 {
    use std::sync::LazyLock;
    // SAFETY: the name is a text that never goes.
    static MESSAGE: LazyLock<u32> = LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    *MESSAGE
}

struct Windows {
    helper: HWND,
    tell: Box<dyn Fn(Told)>,
    /// The newest ones. Older ones are behind them and go soon.
    open: Vec<Pane>,
    fade: Option<Fade>,
    is_locked: bool,
    is_dark: bool,
}

struct Fade {
    windows: Vec<isize>,
    since: Instant,
    comes: bool,
}

impl Windows {
    fn go_on(&mut self, asked: &Receiver<Ask>) {
        let mut message = MSG::default();
        // SAFETY: writes into the message, and passes on what comes.
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            match (message.message, message.wParam.0) {
                (ASKED, _) => {
                    for ask in asked.try_iter() {
                        if self.do_as_asked(ask) {
                            return;
                        }
                    }
                }
                (CHANGED, _) => self.set_timer(SETTLED, SETTLES),
                (LOCKED, is_locked) => self.see(is_locked != 0, self.is_dark),
                // On, or only darker, is not off.
                (SCREENS_ON, how) => self.see(self.is_locked, how == 0),
                (WM_TIMER, LOOK) => self.look(),
                (WM_TIMER, SETTLED) => {
                    self.stop_timer(SETTLED);
                    self.look();
                }
                (WM_TIMER, FADE) => self.fade(),
                (WM_TIMER, OPEN) => self.open(),
                _ => {
                    // SAFETY: that is what a thread with windows does.
                    unsafe { DispatchMessageW(&message) };
                }
            }
        }
    }

    fn set_timer(&self, timer: usize, millis: u32) {
        // SAFETY: goes with the window.
        unsafe { SetTimer(Some(self.helper), timer, millis, None) };
    }

    fn stop_timer(&self, timer: usize) {
        // SAFETY: there is no harm if it is not there.
        let _ = unsafe { KillTimer(Some(self.helper), timer) };
    }

    /// Whether that was all.
    fn do_as_asked(&mut self, ask: Ask) -> bool {
        match ask {
            Ask::Open => self.open(),
            Ask::Show(windows) => self.begin_fade(windows, true),
            Ask::Hide(windows) => self.begin_fade(windows, false),
            Ask::Close(windows) => {
                self.open.retain(|pane| !windows.contains(&pane.window));
                close(&windows);
            }
            Ask::End => {
                close(&self.open.iter().map(|pane| pane.window).collect::<Vec<_>>());
                close(&[self.helper.0 as isize]);
                return true;
            }
        }
        false
    }

    fn see(&mut self, is_locked: bool, is_dark: bool) {
        let before = self.is_locked || self.is_dark;
        (self.is_locked, self.is_dark) = (is_locked, is_dark);
        if before != (is_locked || is_dark) {
            (self.tell)(Told::Away(!before));
        }
    }

    fn open(&mut self) {
        self.stop_timer(OPEN);
        let all = Place::find().context("the desktop isn't there").and_then(|place| {
            screens().into_iter().map(|screen| place.open(screen)).collect::<Result<Vec<_>>>()
        });
        match all {
            Ok(panes) if !panes.is_empty() => {
                self.open.clone_from(&panes);
                (self.tell)(Told::Opened(panes));
            }
            // Explorer may just have started, or there is no screen right now.
            Ok(_) => self.set_timer(OPEN, 1000),
            Err(error) => {
                tracing::debug!(%error, "no place for the wallpaper yet");
                self.set_timer(OPEN, 1000);
            }
        }
    }

    fn begin_fade(&mut self, windows: Vec<isize>, comes: bool) {
        for window in &windows {
            if comes {
                // SAFETY: it is one of ours. Nobody waits for it to be drawn.
                let _ = unsafe { ShowWindow(HWND(*window as *mut _), SW_SHOWNA) };
            }
        }
        self.fade = Some(Fade { windows, since: Instant::now(), comes });
        self.set_timer(FADE, USER_TIMER_MINIMUM);
        self.fade();
    }

    fn fade(&mut self) {
        let Some(Fade { windows, since, comes }) = &self.fade else { return self.stop_timer(FADE) };
        let whole = if *comes { COMES } else { GOES };
        let part = (since.elapsed().as_secs_f32() / whole.as_secs_f32()).min(1.);
        let soft = part * part * (3. - 2. * part);
        let seen = if *comes { soft } else { 1. - soft };
        for window in windows {
            see_through(HWND(*window as *mut _), (seen * 255.).round() as u8);
        }
        if part >= 1. {
            let windows = mem::take(&mut self.fade).map(|fade| fade.windows);
            self.stop_timer(FADE);
            (self.tell)(Told::Done(windows.unwrap_or_default()));
        }
    }

    /// Whether everything is still where it belongs.
    fn look(&mut self) {
        if self.open.is_empty() {
            return;
        }
        let screens = screens();
        let is_right = |pane: &Pane| {
            let window = HWND(pane.window as *mut _);
            let mut place = RECT::default();
            // SAFETY: only asks, also when the window is gone.
            let is_there = unsafe { GetWindowRect(window, &mut place) }.is_ok();
            is_there && Part::from(place) == pane.place && screens.contains(&pane.place)
        };
        let place = Place::find();
        // Without any screen, such as when a laptop is closed, there is no better place either.
        let fits = screens.len() == self.open.len() && self.open.iter().all(is_right);
        // SAFETY: only asks.
        let is_inside = |pane: &Pane, place: &Place| unsafe {
            GetAncestor(HWND(pane.window as *mut _), GA_PARENT) == place.parent
        };
        match place {
            Some(place) if fits && self.open.iter().all(|pane| is_inside(pane, &place)) => {
                place.put_in_order(&self.open);
            }
            _ => {
                self.open.clear();
                (self.tell)(Told::Changed);
            }
        }
    }
}

/// How much one sees of a window.
fn see_through(window: HWND, seen: u8) {
    // SAFETY: it is one of ours, or gone.
    if let Err(error) = unsafe { SetLayeredWindowAttributes(window, COLORREF(0), seen, LWA_ALPHA) } {
        tracing::debug!(%error, "the wallpaper doesn't fade");
    }
}

fn close(windows: &[isize]) {
    for window in windows {
        let window = HWND(*window as *mut _);
        // SAFETY: they belong to this thread, or are gone. What was behind them is drawn again.
        unsafe {
            let parent = GetAncestor(window, GA_PARENT);
            let _ = DestroyWindow(window);
            if !parent.is_invalid() && parent != GetDesktopWindow() {
                let _ = RedrawWindow(Some(parent), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
            }
        }
    }
}

impl From<RECT> for Part {
    fn from(RECT { left, top, right, bottom }: RECT) -> Self {
        Self { left, top, right, bottom }
    }
}

/// Where all screens are.
fn screens() -> Vec<Part> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, place: *mut RECT, all: LPARAM) -> BOOL {
        // SAFETY: Windows calls this with a place, and with what is given below.
        unsafe { (*(all.0 as *mut Vec<Part>)).push((*place).into()) };
        true.into()
    }
    let mut all = Vec::new();
    // SAFETY: it calls the function before it comes back, and at no other time.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut all as isize)) };
    all
}

fn child(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    // SAFETY: only asks.
    unsafe { FindWindowExW(parent, after, class, None) }.ok().filter(|window| !window.is_invalid())
}

fn icons_in(window: HWND) -> Option<HWND> {
    child(Some(window), None, w!("SHELLDLL_DefView"))
}

/// Whether the icons are in this window.
pub(crate) fn has_icons(window: HWND) -> bool {
    icons_in(window).is_some()
}

/// Where the wallpaper belongs.
struct Place {
    parent: HWND,
    /// It goes right behind them, if they are in the same window.
    icons: Option<HWND>,
}

impl Place {
    fn find() -> Option<Self> {
        let desktop = child(None, None, w!("Progman"))?;
        Self::look(desktop).or_else(|| {
            // Explorer makes a window for the wallpaper as soon as it needs one, such as when somebody chooses another
            // wallpaper and the old one fades away. This asks for that.
            let nobody_waits = SMTO_NORMAL | SMTO_ABORTIFHUNG;
            // SAFETY: only numbers go there.
            unsafe { SendMessageTimeoutW(desktop, 0x052c, WPARAM(0xd), LPARAM(1), nobody_waits, PATIENCE, None) };
            Self::look(desktop)
        })
    }

    fn look(desktop: HWND) -> Option<Self> {
        // SAFETY: only asks.
        let style = unsafe { GetWindowLongPtrW(desktop, GWL_EXSTYLE) } as u32;
        if style & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
            let icons = icons_in(desktop)?;
            child(Some(desktop), None, w!("WorkerW"))?;
            return Some(Self { parent: desktop, icons: Some(icons) });
        }
        // The one with the icons is a `WorkerW` as well, and the one with the wallpaper is the next one behind it.
        let mut with_icons = Some(desktop).filter(|desktop| has_icons(*desktop));
        let mut one = None;
        while with_icons.is_none() {
            one = Some(child(None, one, w!("WorkerW"))?);
            with_icons = one.filter(|window| has_icons(*window));
        }
        let parent = child(None, with_icons, w!("WorkerW"))?;
        Some(Self { parent, icons: None })
    }

    fn open(&self, screen: Part) -> Result<Pane> {
        let mut corner = [POINT { x: screen.left, y: screen.top }];
        let (width, height) = (screen.right - screen.left, screen.bottom - screen.top);
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOPARENTNOTIFY;
        // SAFETY: the names are texts that never go, and the class is there since the thread began.
        unsafe {
            MapWindowPoints(None, Some(self.parent), &mut corner);
            let instance = GetModuleHandleW(None)?.into();
            let [POINT { x, y }] = corner;
            // It gets its style before it goes to its place, because Windows wants a window like this there.
            let window =
                CreateWindowExW(style, NAME, None, WS_POPUP, 0, 0, width, height, None, None, Some(instance), None)?;
            see_through(window, 0);
            let go = || -> windows::core::Result<()> {
                SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize);
                SetParent(window, Some(self.parent))?;
                SetWindowPos(window, Some(self.icons.unwrap_or(HWND_TOP)), x, y, width, height, SWP_NOACTIVATE)
            };
            if let Err(error) = go() {
                let _ = DestroyWindow(window);
                return Err(error).context("the wallpaper can't go behind the icons");
            }
            Ok(Pane { window: window.0 as isize, place: screen })
        }
    }

    /// Something of Explorer may have come between the icons and the wallpaper.
    fn put_in_order(&self, panes: &[Pane]) {
        let Some(icons) = self.icons else { return };
        let mut next = icons;
        for _ in panes {
            // SAFETY: only asks.
            let Ok(window) = (unsafe { GetWindow(next, GW_HWNDNEXT) }) else { break };
            if !panes.iter().any(|pane| pane.window == window.0 as isize) {
                tracing::info!("the wallpaper goes back behind the icons");
                for pane in panes {
                    let nothing_else = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    // SAFETY: only its order changes.
                    let _ = unsafe { SetWindowPos(HWND(pane.window as *mut _), Some(icons), 0, 0, 0, 0, nothing_else) };
                }
                break;
            }
            next = window;
        }
    }
}

pub fn is_on_battery() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: only writes into what it is given.
    let is_known = unsafe { GetSystemPowerStatus(&mut power) }.is_ok();
    // Without the cable, or while Windows saves energy for another reason.
    is_known && (power.ACLineStatus == 0 || power.SystemStatusFlag == 1)
}

/// Whether a game, a video or a presentation has a whole screen.
pub fn is_full_screen() -> bool {
    // SAFETY: only asks.
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|state| [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&state))
}

/// When the screen has begun with one of its pictures, and for how long it shows each of them.
pub fn beat_of_screen() -> Option<(Instant, Duration)> {
    let mut about = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let (mut now, mut second) = (0, 0);
    // SAFETY: they only write into what they are given.
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut about).ok()?;
        QueryPerformanceCounter(&mut now).ok()?;
        QueryPerformanceFrequency(&mut second).ok()?;
    }
    let (began, length) = (about.qpcVBlank as i64, about.qpcRefreshPeriod as f64 / second as f64);
    // It can also be the one that comes next.
    let ago = ((now - began) as f64 / second as f64).rem_euclid(length);
    let is_likely = (1. / 1000. ..1. / 10.).contains(&length) && ago.is_finite();
    is_likely.then(|| Some((Instant::now().checked_sub(Duration::from_secs_f64(ago))?, Duration::from_secs_f64(length))))?
}

/// Whether somebody looks at this computer from another one.
pub fn is_remote() -> bool {
    // SAFETY: only asks.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}
