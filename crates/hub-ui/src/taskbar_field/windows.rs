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
    time::Instant,
};

use gpui_kit::{Bounds, SvgRenderer, point, px, size};
use hub_glass::spark::{self, Spark};
use image::RgbaImage;
use windows::{
    Win32::{
        Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, SelectObject,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, SAFEARRAY,
            },
            LibraryLoader::GetModuleHandleW,
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationStructureChangedEventHandler,
                IUIAutomationStructureChangedEventHandler_Impl, StructureChangeType, TreeScope_Descendants,
                TreeScope_Subtree, UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
            },
            Controls::WM_MOUSELEAVE,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, PCWSTR, Ref, Result, implement, w},
};

use super::{FieldDeed, FieldLook, HEIGHT, IconPlace, Looks, Room, find_room, picture, still_icon};
use crate::{assistant_icon, window_icon::paint_wide};

type Does = Box<dyn Fn(FieldDeed) + Send>;

/// Something new for the thread with the windows is in its channel.
const ORDER: u32 = WM_APP;
const MOVES: usize = 1;
/// One picture of a movement, in milliseconds.
const PICTURE: u32 = 15;
/// The same while only its icon moves, which is small.
const SMALL: u32 = 30;
/// How long it takes to appear, and to light up under the pointer.
const APPEARS: f32 = 160.;
const LIGHTS: f32 = 110.;

/// For the one that looks for room.
enum Told {
    Look(FieldLook),
    /// A window has opened, closed, or come to the front, or something new is on the taskbar.
    Changed,
    /// A window has another title.
    Renamed,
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
    /// Without the pointer over it, and with it. The icon comes on top.
    pictures: [RgbaImage; 2],
    icon: Icon,
    look: FieldLook,
    is_dark: bool,
}

/// The assistant's icon and its glow.
struct Icon {
    place: IconPlace,
    /// Row by row, as the window wants it.
    pixels: Vec<Pixel>,
    /// Draws it anew. Gone when it has come to rest, and never there if this computer can't.
    alive: Option<spark::Pixels>,
}

/// Blue, green, red and opacity. The colors are multiplied with that.
type Pixel = [u8; 4];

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
        let (tell_of_changes, tell_of_buttons) = (tell.clone(), tell.clone());
        let windows = thread::Builder::new().name("taskbar field".into()).spawn(move || {
            run(Here::new(orders, tell_of_changes, menu, does), &ready);
        });
        windows.inspect_err(|error| tracing::warn!(%error, "there is no field on the taskbar")).ok()?;
        let owner = owner.recv().ok()?;
        let looks = thread::Builder::new().name("taskbar room".into()).spawn(move || {
            let finder = Finder {
                look,
                painter,
                orders: order,
                tell: tell_of_buttons,
                owner,
                before: None,
                drawn: None,
                hears: 0,
            };
            finder.run(&told);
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

struct Finder {
    look: FieldLook,
    painter: SvgRenderer,
    orders: Sender<Order>,
    /// For what the taskbar says about itself.
    tell: Sender<Told>,
    /// The window that hears of new orders.
    owner: isize,
    before: Option<Room>,
    /// What the pictures that are there were made of.
    drawn: Option<Drawn>,
    /// The taskbar that it listens to. Explorer makes a new one when it starts again.
    hears: isize,
}

/// Hears when a button comes to the taskbar or leaves it. Not every window says that it opens, and icons beside the clock
/// come without one.
#[implement(IUIAutomationStructureChangedEventHandler)]
struct Ear(Sender<Told>);

impl IUIAutomationStructureChangedEventHandler_Impl for Ear_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _: Ref<IUIAutomationElement>,
        _: StructureChangeType,
        _: *const SAFEARRAY,
    ) -> Result<()> {
        let _ = self.0.send(Told::Changed);
        Ok(())
    }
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

impl Finder {
    fn run(mut self, told: &Receiver<Told>) {
        // SAFETY: this thread has not begun anything with COM yet, and ends it below.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // SAFETY: COM is there for as long as this is used.
        let eyes: Result<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
        match eyes {
            Ok(eyes) => {
                self.look_after(told, &eyes);
                // SAFETY: only ours, and nobody waits for them any more.
                let _ = unsafe { eyes.RemoveAllEventHandlers() };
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
        let mut looks = Looks::at(Instant::now());
        loop {
            match told.recv_timeout(looks.next.saturating_duration_since(Instant::now())) {
                Ok(Told::Look(look)) => {
                    self.look = look;
                    looks.next = Instant::now();
                }
                Ok(Told::Changed) => looks.changed(Instant::now()),
                Ok(Told::Renamed) => looks.renamed(Instant::now()),
                Ok(Told::End) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    self.see(eyes);
                    looks.looked(Instant::now());
                }
            }
        }
    }

    fn listen(&mut self, taskbar: isize, eyes: &IUIAutomation) {
        if self.hears == taskbar {
            return;
        }
        self.hears = taskbar;
        // SAFETY: the taskbar is asked for itself, and COM keeps the ear for as long as somebody may tell it something.
        let done = unsafe {
            // What it said about the one before is over.
            let _ = eyes.RemoveAllEventHandlers();
            let ear: IUIAutomationStructureChangedEventHandler = Ear(self.tell.clone()).into();
            eyes.ElementFromHandle(window(taskbar))
                .and_then(|whole| eyes.AddStructureChangedEventHandler(&whole, TreeScope_Subtree, None, &ear))
        };
        if let Err(error) = done {
            tracing::debug!(%error, "the taskbar does not say when it changes");
        }
    }

    fn see(&mut self, eyes: &IUIAutomation) {
        let found = taskbar().and_then(|taskbar| {
            self.listen(taskbar.window, eyes);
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
            let svg = picture(&self.look, area, taskbar.scale, taskbar.is_dark, is_lit);
            paint_wide(&svg, area, &self.painter)
        };
        let (Some(calm), Some(lit)) = (paint(false), paint(true)) else { return };
        let Some(icon) = Icon::at(IconPlace::on(area, taskbar.scale), &self.painter) else { return };
        self.order(Order::Stand(Stand {
            taskbar: taskbar.window,
            left: room.left,
            top: (taskbar.height - height) / 2,
            width: room.width,
            height,
            pictures: [calm, lit],
            icon,
            look: self.look.clone(),
            is_dark: taskbar.is_dark,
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

impl Icon {
    /// This takes a moment, so the thread with the windows gets it when it is done.
    fn at(place: IconPlace, painter: &SvgRenderer) -> Option<Self> {
        let alive = spark::Pixels::new(place.side)
            .inspect_err(|error| tracing::warn!(%error, "the icon on the taskbar can't move"))
            .ok();
        let pixels = match alive {
            Some(_) => Vec::new(),
            None => {
                let still = paint_wide(&still_icon(place)?, (place.side, place.side), painter)?;
                still.pixels().map(multiplied).map(|parts| parts.map(|part| part.round() as u8)).collect()
            }
        };
        Some(Self { place, pixels, alive })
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
    canvas: Option<Canvas>,
    /// The lights of the icon. They go on with what they do wherever the field stands.
    spark: Option<Spark>,
    /// Both from 0 to 1, and where they go.
    shown: (f32, f32),
    light: (f32, f32),
    /// When it was drawn last.
    drawn: Instant,
    moves: bool,
    /// Whether Windows is set to show animations.
    may_move: bool,
    /// Until the next picture, in milliseconds.
    pace: u32,
    /// Since when somebody presses it.
    pressed: Option<Instant>,
    /// Explorer says with this that there is a new taskbar, and Windows that something happened to a window.
    new_taskbar: u32,
    of_windows: u32,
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
            canvas: None,
            spark: None,
            shown: (0., 0.),
            light: (0., 0.),
            drawn: Instant::now(),
            moves: false,
            may_move: true,
            pace: 0,
            pressed: None,
            new_taskbar: 0,
            of_windows: 0,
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
            let _ = SetWindowTextW(field, &HSTRING::from(&new.look.words));
        }
        let look = assistant_icon::look(new.is_dark, new.look.is_still || !crate::system::wants_motion());
        let spark = self.spark.get_or_insert_with(|| Spark::new(look));
        spark.look(look);
        spark.turn_to(new.look.mood);
        self.canvas = Canvas::new(new.width, new.height)
            .inspect_err(|error| tracing::warn!(%error, "the field on the taskbar can't be drawn"))
            .ok();
        (self.stand, self.next, self.shown.1) = (Some(new), None, 1.);
        self.draw();
    }

    fn begin_to_move(&mut self) {
        if !mem::replace(&mut self.moves, true) {
            self.drawn = Instant::now();
            self.may_move = crate::system::wants_motion();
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
        let go = |(now, to): (f32, f32), long: f32| {
            let step = if self.may_move { passed / long } else { 1. };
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
        let is_alive = self.stand.as_ref().is_some_and(|stand| stand.icon.alive.is_some());
        let pace = match () {
            () if !is_done => PICTURE,
            () if is_alive => SMALL,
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
        (self.stand, self.canvas) = (None, None);
        if let Some(field) = self.field {
            // SAFETY: a window of this thread, or none any more.
            let _ = unsafe { ShowWindowAsync(field, SW_HIDE) };
        }
    }

    fn draw(&mut self) {
        let (Some(field), Some(stand), Some(canvas), Some(spark)) =
            (self.field, &mut self.stand, &mut self.canvas, &mut self.spark)
        else {
            return;
        };
        let has_moved = stand.icon.alive.is_some();
        if let Some(alive) = &mut stand.icon.alive {
            // Before it is drawn, so that the last picture shows it at rest.
            let is_moving = spark.is_moving();
            if let Err(error) = alive.draw(spark, &mut stand.icon.pixels) {
                tracing::debug!(%error, "the icon on the taskbar could not be drawn");
            }
            if !is_moving {
                stand.icon.alive = None;
            }
        }
        let new = canvas.paint(stand, self.light.0, has_moved);
        if let Err(error) = canvas.show(field, self.shown.0, new) {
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
    // SAFETY: gives numbers to names, and asks for what the taskbar hears too. That ends with the window.
    unsafe {
        here.new_taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        here.of_windows = RegisterWindowMessageW(w!("SHELLHOOK"));
        if !RegisterShellHookWindow(owner).as_bool() {
            tracing::debug!(error = ?GetLastError(), "the field does not hear of windows that open");
        }
    }
    HERE.set(Some(here));
    let _ = ready.send(owner.0 as isize);
    let mut message = MSG::default();
    // SAFETY: the loop of this thread.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    HERE.set(None);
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
        _ if with(|here| here.of_windows == message).unwrap_or(false) => match w.0 as u32 & !HSHELL_HIGHBIT {
            HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWACTIVATED => has_changed(),
            HSHELL_REDRAW => drop(with(|here| drop(here.tell.send(Told::Renamed)))),
            _ => {}
        },
        _ => return None,
    }
    Some(LRESULT(0))
}

fn hear_field(field: HWND, message: u32) -> Option<LRESULT> {
    match message {
        // Whatever somebody works with stays in front, and hears of the keys. This comes before the button is down.
        WM_MOUSEACTIVATE => {
            with(|here| here.pressed = Some(Instant::now()));
            return Some(LRESULT(MA_NOACTIVATE as isize));
        }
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
                here.pressed = None;
                here.turn_to(0.);
            });
        }
        WM_LBUTTONDOWN => drop(with(|here| here.pressed = here.pressed.or(Some(Instant::now())))),
        WM_LBUTTONUP => {
            with(|here| {
                if let Some(pressed) = here.pressed.take()
                    && let Some(place) = place_of(field)
                {
                    (here.does)(FieldDeed::Clicked(place, pressed));
                }
            });
        }
        WM_RBUTTONUP => {
            let chosen = with(|here| {
                here.pressed = None;
                (here.owner, here.menu.clone())
            })
            .and_then(|(owner, menu)| ask(owner, &menu));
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

/// What the window shows. It stays, so that only what is new has to be painted.
struct Canvas {
    context: HDC,
    picture: HBITMAP,
    pixels: *mut Pixel,
    width: i32,
    height: i32,
    /// How much light it was painted with.
    light: Option<f32>,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Result<Self> {
        let about = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // From the top.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Windows reads the description during the call, and what is made here is taken away with the canvas.
        unsafe {
            let mut pixels = std::ptr::null_mut();
            let picture = CreateDIBSection(None, &about, DIB_RGB_COLORS, &mut pixels, None, 0)?;
            let context = CreateCompatibleDC(None);
            SelectObject(context, picture.into());
            Ok(Self { context, picture, pixels: pixels.cast(), width, height, light: None })
        }
    }

    /// Paints a mixture of both pictures, and the icon over it. Says what of it is new.
    fn paint(&mut self, stand: &Stand, light: f32, has_moved: bool) -> Option<RECT> {
        let Icon { place: IconPlace { left, top, side }, pixels: icon, .. } = &stand.icon;
        let (left, top, side) = (*left, *top, *side as i32);
        let whole = RECT { left: 0, top: 0, right: self.width, bottom: self.height };
        let small = RECT {
            left: left.max(0),
            top: top.max(0),
            right: (left + side).min(self.width),
            bottom: (top + side).min(self.height),
        };
        let new = if self.light.replace(light) != Some(light) { whole } else { small };
        if new == small && !has_moved {
            return None;
        }
        let [calm, lit] = &stand.pictures;
        // SAFETY: Windows gave as many as were asked for. Nobody else has them, and the one that shows them is this thread.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize) };
        for y in new.top..new.bottom {
            for x in new.left..new.right {
                let [calm, lit] = [calm, lit].map(|picture| multiplied(picture.get_pixel(x as u32, y as u32)));
                let is_in = |at: i32, from: i32| (from..from + side).contains(&at);
                let icon = if is_in(x, left) && is_in(y, top) {
                    icon.get(((y - top) * side + x - left) as usize).copied().unwrap_or_default()
                } else {
                    Pixel::default()
                };
                let behind = 1. - f32::from(icon[3]) / 255.;
                pixels[(y * self.width + x) as usize] = std::array::from_fn(|part| {
                    let under = calm[part] + (lit[part] - calm[part]) * light;
                    (under * behind + f32::from(icon[part])).round() as u8
                });
            }
        }
        Some(new)
    }

    /// Puts it into the window. `new` is what the window does not have yet.
    fn show(&self, window: HWND, shown: f32, new: Option<RECT>) -> Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (shown * 255.).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let (size, from) = (SIZE { cx: self.width, cy: self.height }, POINT::default());
        let new = new.unwrap_or_default();
        let about = UPDATELAYEREDWINDOWINFO {
            cbSize: mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            psize: &size,
            hdcSrc: self.context,
            pptSrc: &from,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: &new,
            ..Default::default()
        };
        // SAFETY: everything it points to is there until the call is over.
        unsafe { UpdateLayeredWindowIndirect(window, &about).ok() }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: both were made with this, and nobody else has them.
        unsafe {
            let _ = DeleteDC(self.context);
            let _ = DeleteObject(self.picture.into());
        }
    }
}

/// The parts of a [`Pixel`].
fn multiplied(&image::Rgba([red, green, blue, opacity]): &image::Rgba<u8>) -> [f32; 4] {
    let part = |color: u8| f32::from(color) * f32::from(opacity) / 255.;
    [part(blue), part(green), part(red), f32::from(opacity)]
}
