//! The field on the taskbar of Windows 11, see [`super`].
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    mem,
    sync::{
        OnceLock,
        atomic::{AtomicIsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use gpui_kit::{Bounds, SvgRenderer, point, px, size};
use image::RgbaImage;
use windows::{
    Win32::{
        Foundation::{COLORREF, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
            LibraryLoader::GetModuleHandleW,
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{
                CUIAutomation, HWINEVENTHOOK, IUIAutomation, SetWinEventHook, TreeScope_Descendants,
                UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UnhookWinEvent,
            },
            Controls::WM_MOUSELEAVE,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, PCWSTR, Result, w},
};

use super::{FieldDeed, FieldLook, HEIGHT, Room, find_room, picture};
use crate::window_icon::paint_wide;

type Does = Box<dyn Fn(FieldDeed) + Send>;

/// The taskbar moves what is on it for a moment when a program opens.
const SETTLED: [Duration; 2] = [Duration::from_millis(150), Duration::from_millis(700)];
/// How often it looks for changes that nobody tells it about, such as another icon beside the clock.
const LOOK_AGAIN: Duration = Duration::from_secs(4);
/// Something new for the thread with the windows is in its channel.
const ORDER: u32 = WM_APP;
const MOVES: usize = 1;
/// One picture of a movement, in milliseconds.
const PICTURE: u32 = 15;
/// The same while it only breathes, which nobody sees more often.
const SLOWLY: u32 = 50;
/// How long it takes to appear, and to light up under the pointer.
const APPEARS: f32 = 160.;
const LIGHTS: f32 = 110.;
/// It breathes this slowly while something goes on.
const BREATH: f32 = 2400.;

/// For the one that looks for room.
enum Told {
    Look(FieldLook),
    /// Something else is in front, so the taskbar may have changed.
    Changed,
    End,
}

/// For the one with the windows.
enum Order {
    Stand(Stand),
    Hide,
}

struct Stand {
    taskbar: isize,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    /// Without the pointer over it, and with it.
    pictures: [RgbaImage; 2],
    words: String,
    is_busy: bool,
}

impl Stand {
    fn is_at_the_same_place(&self, other: &Self) -> bool {
        let place = |stand: &Self| (stand.taskbar, stand.left, stand.top, stand.width, stand.height);
        place(self) == place(other)
    }
}

pub struct Field(Sender<Told>);

/// Before Windows 11, the taskbar has its search in the same place, and other things beside each other.
pub fn is_possible() -> bool {
    static BUILD: OnceLock<bool> = OnceLock::new();
    const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    *BUILD.get_or_init(|| {
        let build = windows_registry::LOCAL_MACHINE.open(VERSION).and_then(|key| key.get_string("CurrentBuild"));
        build.ok().and_then(|build| build.parse::<u32>().ok()).is_some_and(|build| build >= 22000)
    })
}

impl Field {
    pub fn show(look: FieldLook, menu: Vec<String>, painter: SvgRenderer, does: Does) -> Option<Self> {
        if !is_possible() {
            return None;
        }
        let (tell, told) = channel();
        let (order, orders) = channel();
        let (ready, owner) = channel();
        let tell_of_changes = tell.clone();
        let windows = thread::Builder::new().name("taskbar field".into()).spawn(move || {
            run(Here::new(orders, tell_of_changes, menu, does), &ready);
        });
        windows.inspect_err(|error| tracing::warn!(%error, "there is no field on the taskbar")).ok()?;
        let owner = owner.recv().ok()?;
        let looks = thread::Builder::new().name("taskbar room".into()).spawn(move || {
            Looks { look, painter, orders: order, owner, before: None, drawn: None }.run(&told);
        });
        looks.inspect_err(|error| tracing::warn!(%error, "there is no field on the taskbar")).ok()?;
        Some(Self(tell))
    }

    pub fn set(&self, look: FieldLook) {
        let _ = self.0.send(Told::Look(look));
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        let _ = self.0.send(Told::End);
    }
}

// Where there is room

struct Looks {
    look: FieldLook,
    painter: SvgRenderer,
    orders: Sender<Order>,
    /// The window that hears of new orders.
    owner: isize,
    before: Option<Room>,
    /// What the pictures that are there were made of.
    drawn: Option<Drawn>,
}

#[derive(PartialEq)]
struct Drawn {
    look: FieldLook,
    taskbar: Taskbar,
    room: Room,
}

/// What the field has to know about the taskbar.
#[derive(Clone, Copy, PartialEq)]
struct Taskbar {
    window: isize,
    width: i32,
    height: i32,
    scale: f32,
    is_dark: bool,
}

impl Looks {
    fn run(mut self, told: &Receiver<Told>) {
        // SAFETY: this thread has not begun anything with COM yet, and ends it below.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // SAFETY: COM is there for as long as this is used.
        let eyes: Result<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
        match eyes {
            Ok(eyes) => {
                self.look_after(told, &eyes);
                drop(eyes);
            }
            Err(error) => tracing::warn!(%error, "the field cannot see what is on the taskbar"),
        }
        self.order(Order::Hide);
        // SAFETY: the window is one of ours. It takes the field along, and with it the other thread ends.
        let _ = unsafe { PostMessageW(Some(window(self.owner)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if com.is_ok() {
            // SAFETY: as often as it was begun.
            unsafe { CoUninitialize() };
        }
    }

    fn look_after(&mut self, told: &Receiver<Told>, eyes: &IUIAutomation) {
        // When it looks again, soonest first.
        let mut times = vec![Instant::now()];
        loop {
            let now = Instant::now();
            let next = times.first().copied().unwrap_or(now + LOOK_AGAIN);
            match told.recv_timeout(next.saturating_duration_since(now)) {
                Ok(Told::Look(look)) => {
                    self.look = look;
                    times = vec![Instant::now()];
                }
                Ok(Told::Changed) => times = SETTLED.map(|after| Instant::now() + after).to_vec(),
                Ok(Told::End) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    if !times.is_empty() {
                        times.remove(0);
                    }
                    if times.is_empty() {
                        times.push(Instant::now() + LOOK_AGAIN);
                    }
                    self.see(eyes);
                }
            }
        }
    }

    fn see(&mut self, eyes: &IUIAutomation) {
        let found = taskbar().and_then(|taskbar| {
            let taken = taken(&taskbar, eyes)
                .inspect_err(|error| tracing::debug!(%error, "the taskbar does not say what is on it"))
                .ok()?;
            Some((taskbar, find_room(&taken, taskbar.scale, self.before)?))
        });
        let Some((taskbar, room)) = found else {
            self.before = None;
            if self.drawn.take().is_some() {
                self.order(Order::Hide);
            }
            return;
        };
        self.before = Some(room);
        let new = Drawn { look: self.look.clone(), taskbar, room };
        // SAFETY: only asks. Explorer takes the field along when it ends.
        let is_there = unsafe { IsWindow(Some(window(FIELD.load(Ordering::Relaxed)))).as_bool() };
        if is_there && self.drawn.as_ref() == Some(&new) {
            return;
        }
        let height = ((HEIGHT * taskbar.scale).round() as i32).min(taskbar.height - 4).max(1);
        let area = (room.width as u32, height as u32);
        let paint = |is_lit| {
            let svg = picture(&self.look, area, taskbar.scale, taskbar.is_dark, is_lit)?;
            paint_wide(&svg, area, &self.painter)
        };
        let (Some(calm), Some(lit)) = (paint(false), paint(true)) else { return };
        self.order(Order::Stand(Stand {
            taskbar: taskbar.window,
            left: room.left,
            top: (taskbar.height - height) / 2,
            width: room.width,
            height,
            pictures: [calm, lit],
            words: self.look.words.clone(),
            is_busy: self.look.is_busy,
        }));
        self.drawn = Some(new);
    }

    fn order(&self, order: Order) {
        if self.orders.send(order).is_ok() {
            // SAFETY: only leaves a message for a window of ours.
            let _ = unsafe { PostMessageW(Some(window(self.owner)), ORDER, WPARAM(0), LPARAM(0)) };
        }
    }
}

/// The taskbar on the main screen. Nothing while there is none, or if it stands at the side.
fn taskbar() -> Option<Taskbar> {
    // SAFETY: only asks, and Windows writes into something that is there.
    let (taskbar, bounds, dpi) = unsafe {
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        let mut bounds = RECT::default();
        GetWindowRect(taskbar, &mut bounds).ok()?;
        (taskbar, bounds, GetDpiForWindow(taskbar))
    };
    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    let scale = dpi.max(96) as f32 / 96.;
    (width > height * 4).then(|| Taskbar { window: taskbar.0 as isize, width, height, scale, is_dark: is_dark() })
}

/// What the taskbar looks like, which people can choose apart from the look of programs.
fn is_dark() -> bool {
    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    let light = windows_registry::CURRENT_USER.open(PERSONALIZE).and_then(|key| key.get_u32("SystemUsesLightTheme"));
    light.map_or(true, |light| light == 0)
}

/// Where something is on the taskbar already: its buttons, and what other programs have put there.
fn taken(taskbar: &Taskbar, eyes: &IUIAutomation) -> Result<Vec<(i32, i32)>> {
    let mut bounds = RECT::default();
    let mut taken = Vec::new();
    // SAFETY: only asks. All of it is kept by COM for as long as it is used here.
    unsafe {
        GetWindowRect(window(taskbar.window), &mut bounds)?;
        let button =
            eyes.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0))?;
        let wants = eyes.CreateCacheRequest()?;
        wants.AddProperty(UIA_BoundingRectanglePropertyId)?;
        let whole = eyes.ElementFromHandle(window(taskbar.window))?;
        // All at once, because each question goes to Explorer and back.
        let buttons = whole.FindAllBuildCache(TreeScope_Descendants, &button, &wants)?;
        for at in 0..buttons.Length()? {
            let place = buttons.GetElement(at)?.CachedBoundingRectangle()?;
            taken.push((place.left - bounds.left, place.right - bounds.left));
        }
        // Without any button it is not done yet, and everything would look free.
        if !taken.is_empty() {
            let mut others =
                Others { taskbar: bounds, explorer: process_of(window(taskbar.window)), found: Vec::new() };
            let _ =
                EnumChildWindows(Some(window(taskbar.window)), Some(note_other), LPARAM((&raw mut others) as isize));
            taken.append(&mut others.found);
        }
    }
    Ok(taken)
}

struct Others {
    taskbar: RECT,
    explorer: u32,
    found: Vec<(i32, i32)>,
}

fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: only asks.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

/// Notes a window on the taskbar that neither Explorer nor we have made.
unsafe extern "system" fn note_other(other: HWND, others: LPARAM) -> BOOL {
    // SAFETY: that is what `taken` gives, which waits for this.
    let others = unsafe { &mut *(others.0 as *mut Others) };
    let is_ours = other.0 as isize == FIELD.load(Ordering::Relaxed);
    let mut place = RECT::default();
    // SAFETY: only asks.
    let is_there = unsafe { IsWindowVisible(other).as_bool() && GetWindowRect(other, &mut place).is_ok() };
    if is_there && !is_ours && process_of(other) != others.explorer {
        others.found.push((place.left - others.taskbar.left, place.right - others.taskbar.left));
    }
    true.into()
}

// The windows

/// The field, for the thread that looks for room.
static FIELD: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static HERE: RefCell<Option<Here>> = const { RefCell::new(None) };
}

/// What the thread with the windows knows.
struct Here {
    orders: Receiver<Order>,
    tell: Sender<Told>,
    menu: Vec<String>,
    does: Does,
    owner: HWND,
    field: Option<HWND>,
    /// What is in view, and what comes after it has faded out.
    stand: Option<Stand>,
    next: Option<Stand>,
    /// Both from 0 to 1, and where they go.
    shown: (f32, f32),
    light: (f32, f32),
    /// When it was drawn last, and since when it is busy.
    drawn: Instant,
    busy: Option<Instant>,
    moves: bool,
    /// Until the next picture, in milliseconds.
    pace: u32,
    is_pressed: bool,
    /// Explorer says with this that there is a new taskbar.
    new_taskbar: u32,
}

impl Here {
    fn new(orders: Receiver<Order>, tell: Sender<Told>, menu: Vec<String>, does: Does) -> Self {
        Self {
            orders,
            tell,
            menu,
            does,
            owner: HWND::default(),
            field: None,
            stand: None,
            next: None,
            shown: (0., 0.),
            light: (0., 0.),
            drawn: Instant::now(),
            busy: None,
            moves: false,
            pace: 0,
            is_pressed: false,
            new_taskbar: 0,
        }
    }

    /// The field, on this taskbar. It belongs to that, so it is gone when Explorer starts again.
    fn field_on(&mut self, taskbar: isize) -> Option<HWND> {
        if let Some(field) = self.field {
            // SAFETY: only asks.
            if unsafe { IsWindow(Some(field)).as_bool() && GetParent(field).is_ok_and(|p| p == window(taskbar)) } {
                return Some(field);
            }
            // SAFETY: made by this thread. It may be gone already.
            let _ = unsafe { DestroyWindow(field) };
        }
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        // SAFETY: the class is there for as long as the program is, and the taskbar may be gone, which is an error then.
        let field = unsafe {
            let class = PCWSTR(CLASS.as_ptr());
            CreateWindowExW(style, class, None, WS_CHILD, 0, 0, 0, 0, Some(window(taskbar)), None, None, None)
        };
        self.field = field.inspect_err(|error| tracing::warn!(%error, "there is no field on the taskbar")).ok();
        self.shown.0 = 0.;
        FIELD.store(self.field.map_or(0, |field| field.0 as isize), Ordering::Relaxed);
        self.field
    }

    fn take_orders(&mut self) {
        while let Ok(order) = self.orders.try_recv() {
            match order {
                Order::Hide => (self.next, self.shown.1) = (None, 0.),
                Order::Stand(new) => {
                    let is_there = self.stand.as_ref().is_some_and(|stand| stand.is_at_the_same_place(&new));
                    // SAFETY: only asks.
                    let is_alive = self.field.is_some_and(|field| unsafe { IsWindow(Some(field)).as_bool() });
                    if is_alive && !is_there && self.shown.0 > 0. {
                        // It fades out here and comes back there, so nothing slides over other buttons.
                        (self.next, self.shown.1) = (Some(new), 0.);
                    } else {
                        self.take_place(new);
                    }
                }
            }
        }
        self.begin_to_move();
    }

    fn take_place(&mut self, new: Stand) {
        let Some(field) = self.field_on(new.taskbar) else { return };
        // SAFETY: a window of this thread. It does not wait for the taskbar, which belongs to Explorer.
        unsafe {
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS;
            let _ = SetWindowPos(field, Some(HWND_TOP), new.left, new.top, new.width, new.height, flags);
            // For those who have the screen read to them.
            let _ = SetWindowTextW(field, &HSTRING::from(&new.words));
        }
        self.busy = new.is_busy.then(|| self.busy.unwrap_or_else(Instant::now));
        (self.stand, self.next, self.shown.1) = (Some(new), None, 1.);
        self.draw();
    }

    fn begin_to_move(&mut self) {
        if !mem::replace(&mut self.moves, true) {
            self.drawn = Instant::now();
            self.pace = 0;
        }
        if self.pace != PICTURE {
            self.begin_to_move_at(PICTURE);
        }
    }

    fn begin_to_move_at(&mut self, pace: u32) {
        self.pace = pace;
        // SAFETY: goes with the window, which this thread has made. It takes the place of the one before.
        unsafe { SetTimer(Some(self.owner), MOVES, pace, None) };
    }

    /// The next picture of a movement.
    fn step(&mut self) {
        let passed = self.drawn.elapsed().as_secs_f32() * 1000.;
        self.drawn = Instant::now();
        let may_move = crate::system::wants_motion();
        let go = |(now, to): (f32, f32), long: f32| {
            let step = if may_move { passed / long } else { 1. };
            (if to > now { (now + step).min(to) } else { (now - step).max(to) }, to)
        };
        self.shown = go(self.shown, APPEARS);
        self.light = go(self.light, LIGHTS);
        if self.shown.0 == 0. && self.shown.1 == 0. {
            match self.next.take() {
                Some(next) => return self.take_place(next),
                None => self.hide(),
            }
        }
        self.draw();
        let is_done = self.shown.0 == self.shown.1 && self.light.0 == self.light.1;
        let breathes = self.busy.is_some() && may_move && self.stand.is_some();
        let pace = match () {
            () if !is_done => PICTURE,
            () if breathes => SLOWLY,
            () => {
                self.moves = false;
                // SAFETY: the timer of a window of this thread.
                let _ = unsafe { KillTimer(Some(self.owner), MOVES) };
                return;
            }
        };
        if self.pace != pace {
            self.begin_to_move_at(pace);
        }
    }

    fn hide(&mut self) {
        self.stand = None;
        if let Some(field) = self.field {
            // SAFETY: a window of this thread, or none any more.
            let _ = unsafe { ShowWindowAsync(field, SW_HIDE) };
        }
    }

    fn draw(&self) {
        let (Some(field), Some(stand)) = (self.field, &self.stand) else { return };
        let breath = self.busy.map_or(0., |since| {
            let turn = since.elapsed().as_secs_f32() * 1000. / BREATH * std::f32::consts::TAU;
            (1. - turn.cos()) * 0.5
        });
        let light = self.light.0.max(breath);
        if let Err(error) = paint_window(field, &stand.pictures, light, self.shown.0) {
            tracing::debug!(%error, "the field on the taskbar could not be drawn");
        }
    }

    fn turn_to(&mut self, light: f32) {
        self.light.1 = light;
        self.begin_to_move();
    }
}

const CLASS: &[u16] = &{
    // "HomeHubTaskbarField" as Windows writes it.
    let letters = *b"HomeHubTaskbarField";
    let mut wide = [0_u16; 20];
    let mut at = 0;
    while at < letters.len() {
        wide[at] = letters[at] as u16;
        at += 1;
    }
    wide
};

fn window(number: isize) -> HWND {
    HWND(number as *mut _)
}

/// Makes the windows and does what they are told, until the owner is closed.
fn run(mut here: Here, ready: &Sender<isize>) {
    let made = || -> Result<HWND> {
        // SAFETY: the function and the name are there for as long as the program is. Nobody sees the owner. It is there for
        // the menu, which needs a window that can be in front.
        unsafe {
            let program = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(hear),
                hInstance: program,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: PCWSTR(CLASS.as_ptr()),
                ..Default::default()
            };
            // Another field may have made it before.
            if RegisterClassW(&class) == 0 {
                tracing::debug!(error = ?GetLastError(), "the kind of window for the taskbar was there already");
            }
            let name = PCWSTR(CLASS.as_ptr());
            CreateWindowExW(WS_EX_TOOLWINDOW, name, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(program), None)
        }
    };
    let owner = match made() {
        Ok(owner) => owner,
        Err(error) => return tracing::warn!(%error, "there is no field on the taskbar"),
    };
    here.owner = owner;
    // SAFETY: only gives a number to a name.
    here.new_taskbar = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    HERE.set(Some(here));
    // SAFETY: the function is there as long as the program is, and it is called on this thread.
    let hook = unsafe {
        let (event, flags) = (EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetWinEventHook(event, event, None, Some(on_other_in_front), 0, 0, flags)
    };
    let _ = ready.send(owner.0 as isize);
    let mut message = MSG::default();
    // SAFETY: the loop of this thread.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = UnhookWinEvent(hook);
    }
    HERE.set(None);
}

unsafe extern "system" fn on_other_in_front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    has_changed();
}

fn has_changed() {
    with(|here| drop(here.tell.send(Told::Changed)));
}

/// Nothing if this is called while it is busy already, which Windows does in the middle of some calls.
fn with<T>(does: impl FnOnce(&mut Here) -> T) -> Option<T> {
    HERE.with(|here| Some(does(here.try_borrow_mut().ok()?.as_mut()?)))
}

unsafe extern "system" fn hear(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let is_owner = with(|here| here.owner == window).unwrap_or(false);
    let is_known = if is_owner { hear_owner(window, message, w) } else { hear_field(window, message) };
    if let Some(answer) = is_known {
        return answer;
    }
    // SAFETY: passes on what it got.
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn hear_owner(owner: HWND, message: u32, w: WPARAM) -> Option<LRESULT> {
    match message {
        ORDER => drop(with(Here::take_orders)),
        WM_TIMER if w.0 == MOVES => drop(with(Here::step)),
        // Another look for the taskbar, or another screen.
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            has_changed();
            return None;
        }
        WM_CLOSE => {
            if let Some(field) = with(|here| here.field.take()).flatten() {
                FIELD.store(0, Ordering::Relaxed);
                // SAFETY: made by this thread. It may be gone already.
                let _ = unsafe { DestroyWindow(field) };
            }
            // SAFETY: made by this thread, which ends after that.
            unsafe {
                let _ = DestroyWindow(owner);
                PostQuitMessage(0);
            }
        }
        _ if with(|here| here.new_taskbar == message).unwrap_or(false) => has_changed(),
        _ => return None,
    }
    Some(LRESULT(0))
}

fn hear_field(field: HWND, message: u32) -> Option<LRESULT> {
    match message {
        // Whatever somebody works with stays in front, and hears of the keys.
        WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_MOUSEMOVE => {
            with(|here| {
                if here.light.1 == 0. {
                    let mut leaves = TRACKMOUSEEVENT {
                        cbSize: mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: field,
                        dwHoverTime: 0,
                    };
                    // SAFETY: Windows only reads it during the call.
                    let _ = unsafe { TrackMouseEvent(&mut leaves) };
                    here.turn_to(1.);
                }
            });
        }
        WM_MOUSELEAVE => {
            with(|here| {
                here.is_pressed = false;
                here.turn_to(0.);
            });
        }
        WM_LBUTTONDOWN => drop(with(|here| here.is_pressed = true)),
        WM_LBUTTONUP => {
            with(|here| {
                if mem::take(&mut here.is_pressed)
                    && let Some(place) = place_of(field)
                {
                    (here.does)(FieldDeed::Clicked(place));
                }
            });
        }
        WM_RBUTTONUP => {
            let chosen = with(|here| (here.owner, here.menu.clone())).and_then(|(owner, menu)| ask(owner, &menu));
            if let Some(chosen) = chosen {
                with(|here| (here.does)(FieldDeed::Chosen(chosen)));
            }
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

/// Where it is on the screen, in the units of the app.
fn place_of(field: HWND) -> Option<Bounds<gpui_kit::Pixels>> {
    let mut place = RECT::default();
    // SAFETY: only asks.
    let scale = unsafe {
        GetWindowRect(field, &mut place).ok()?;
        GetDpiForWindow(field).max(96) as f32 / 96.
    };
    let long = |length: i32| px(length as f32 / scale);
    let origin = point(long(place.left), long(place.top));
    Some(Bounds { origin, size: size(long(place.right - place.left), long(place.bottom - place.top)) })
}

/// Shows the menu at the pointer, and waits until somebody has chosen something or not. Messages go on meanwhile.
fn ask(owner: HWND, entries: &[String]) -> Option<usize> {
    // SAFETY: the menu is made and taken away here, and the owner is a window of this thread.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (number, entry) in entries.iter().enumerate() {
            let _ = AppendMenuW(menu, MF_STRING, number + 1, &HSTRING::from(entry));
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Otherwise it stays open when somebody clicks somewhere else.
        let _ = SetForegroundWindow(owner);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, None, owner, None);
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        usize::try_from(chosen.0).ok()?.checked_sub(1)
    }
}

/// Puts a mixture of both pictures into the window, as it wants it: blue, green and red multiplied by the opacity.
fn paint_window(window: HWND, [calm, lit]: &[RgbaImage; 2], light: f32, shown: f32) -> Result<()> {
    let (width, height) = calm.dimensions();
    let about = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // From the top.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: everything that is made here is taken away here, and Windows gives as many bytes as were asked for.
    unsafe {
        let mut bytes = std::ptr::null_mut();
        let picture = CreateDIBSection(None, &about, DIB_RGB_COLORS, &mut bytes, None, 0)?;
        let into = std::slice::from_raw_parts_mut(bytes.cast::<[u8; 4]>(), (width * height) as usize);
        for ((into, calm), lit) in into.iter_mut().zip(calm.pixels()).zip(lit.pixels()) {
            let part = |at: usize| {
                let of = |pixel: &image::Rgba<u8>| {
                    let opacity = f32::from(pixel[3]);
                    if at == 3 { opacity } else { f32::from(pixel[at]) * opacity / 255. }
                };
                (of(calm) + (of(lit) - of(calm)) * light).round() as u8
            };
            *into = [part(2), part(1), part(0), part(3)];
        }
        let canvas = CreateCompatibleDC(None);
        let before = SelectObject(canvas, picture.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (shown * 255.).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let (size, from) = (SIZE { cx: width as i32, cy: height as i32 }, POINT::default());
        let drawn = UpdateLayeredWindow(
            window,
            None,
            None,
            Some(&size),
            Some(canvas),
            Some(&from),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(canvas, before);
        let _ = DeleteDC(canvas);
        let _ = DeleteObject(picture.into());
        drawn
    }
}
