//! Frosted glass for parts of a window, such as its sidebar: the desktop and other windows shine through it as soft colors.
//!
//! Windows does all of that while it puts together the screen, so it is live, it goes along when the window is moved,
//! and nobody records anything. It lies below what the window draws, and the window has to leave out what should be seen
//! through. The corners, the line around a window and its shadow are those of Windows, which cuts the glass off with them.
//! It leaves nobody a say in how round they are, and two of them never fit together.
//!
//! This rests on functions that Windows has for itself, see [`private`]. Where one of them is missing there is an error,
//! and the window needs something else to lie on.
#![allow(unsafe_code)]

mod effects;
mod private;

use std::{
    cell::{OnceCell, RefCell},
    cmp::Ordering,
    rc::{Rc, Weak},
};

use windows::{
    System::{DispatcherQueue, DispatcherQueueController},
    UI::{
        Color,
        Composition::{
            CompositionEffectFactory, CompositionStretch, CompositionSurfaceBrush, CompositionVisualSurface,
            Compositor, ContainerVisual, Desktop::DesktopWindowTarget, SpriteVisual, Visual,
        },
    },
    Win32::{
        Foundation::{HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::D2D1CreateDevice,
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice},
            DirectComposition::IDCompositionDesktopDevice,
            Dxgi::IDXGIDevice,
            Gdi::ClientToScreen,
        },
        System::Threading::GetCurrentProcessId,
        System::WinRT::{
            Composition::ICompositorDesktopInterop, CreateDispatcherQueueController, DQTAT_COM_NONE,
            DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, GW_HWNDNEXT, GetClassNameW, GetClientRect,
                GetDesktopWindow, GetPropW, GetSystemMetrics, GetTopWindow, GetWindow, GetWindowRect,
                GetWindowThreadProcessId, IsWindowVisible, RemovePropW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOMOVE, SWP_NOZORDER, SetPropW, WINDOWPOS,
                WINEVENT_OUTOFCONTEXT, WM_DISPLAYCHANGE, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING,
            },
        },
    },
    core::{Error, HSTRING, Interface, PCWSTR, Result, w},
};
use windows_numerics::{Vector2, Vector3};

use self::{
    effects::{blur, factory, given, through},
    private::{Asking, Others},
};
use crate::Through;

/// How the glass of a window looks. Lengths are in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How soft what is behind becomes, as the standard deviation of a blur.
    pub blur: f32,
    /// What the glass does to light and colors.
    pub through: Through,
}

/// The glass of one window. It goes when this is dropped.
pub struct ScreenGlass(Rc<RefCell<Pane>>);

impl ScreenGlass {
    /// Has to be called on the thread of the window, and nothing else may put visuals below what the window draws.
    pub fn new(window: HWND, look: Look) -> Result<Self> {
        // SAFETY: a window can hold a number under any name.
        unsafe { SetPropW(window, IS_GLASS, Some(HANDLE(std::ptr::dangling_mut())))? };
        // Whoever is behind it has to know before it can look at them.
        look_again();
        let pane = Rc::new(RefCell::new(Pane::new(window, look)?));
        // SAFETY: the pane lives until the window forgets about it, which happens in `drop`.
        unsafe { SetWindowSubclass(window, Some(listen), SUBCLASS, Rc::as_ptr(&pane) as usize).ok()? };
        PANES.with_borrow_mut(|panes| panes.push(Rc::downgrade(&pane)));
        let made = Self(pane);
        Ok(made)
    }

    pub fn change(&self, look: Look) -> Result<()> {
        let mut pane = self.0.borrow_mut();
        if pane.look == look { Ok(()) } else { pane.build(look) }
    }

    /// Which parts of the window show something of the glass, in pixels from its upper left corner. Windows does nothing
    /// for the others. Without any it is the whole window, as in the beginning.
    pub fn only(&self, parts: &[RECT]) -> Result<()> {
        let mut pane = self.0.borrow_mut();
        if pane.parts == parts {
            return Ok(());
        }
        let is_as_many = pane.parts.len() == parts.len();
        pane.parts = parts.to_vec();
        if is_as_many {
            return pane.fit(place_of(pane.window));
        }
        let look = pane.look;
        pane.build(look)
    }
}

impl Drop for ScreenGlass {
    fn drop(&mut self) {
        let window = self.0.borrow().window;
        // SAFETY: takes away what `new` has added. It may have gone with the window already.
        let _ = unsafe { RemoveWindowSubclass(window, Some(listen), SUBCLASS) };
        // SAFETY: the same.
        let _ = unsafe { RemovePropW(window, IS_GLASS) };
        PANES.with_borrow_mut(|panes| {
            panes.retain(|pane| pane.upgrade().is_some_and(|pane| !Rc::ptr_eq(&pane, &self.0)))
        });
    }
}

/// What all windows on this thread share. It stays until the program ends, and Windows cleans it up then. Nothing here may
/// let go of it at the end: the threads that draw on a computer without a graphics card are gone by then, and the program
/// would crash because it waits for them.
struct Shared {
    compositor: Compositor,
    device: IDCompositionDesktopDevice,
    asking: Asking,
    _queue: Option<DispatcherQueueController>,
}

thread_local! {
    static SHARED: OnceCell<&'static Shared> = const { OnceCell::new() };
    static PANES: RefCell<Vec<Weak<RefCell<Pane>>>> = const { RefCell::new(Vec::new()) };
}

impl Shared {
    fn get() -> Result<&'static Self> {
        SHARED.with(|shared| {
            if let Some(shared) = shared.get() {
                return Ok(*shared);
            }
            let made = Self::new()?;
            Ok(*shared.get_or_init(|| Box::leak(Box::new(made))))
        })
    }

    fn new() -> Result<Self> {
        // SAFETY: each of these only makes something new, out of what lives during the call.
        let (queue, drawing) = unsafe {
            let queue = match DispatcherQueue::GetForCurrentThread() {
                Ok(_) => None,
                Err(_) => Some(CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                })?),
            };
            let mut device = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device: IDXGIDevice = device.ok_or_else(Error::empty)?.cast()?;
            (queue, D2D1CreateDevice(&device, None)?)
        };
        let (compositor, device) = private::compositor(&drawing)?;
        for event in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_REORDER] {
            // SAFETY: the function is there for as long as the program, and is called on this thread.
            unsafe { SetWinEventHook(event, event, None, Some(on_other_order), 0, 0, WINEVENT_OUTOFCONTEXT) };
        }
        Ok(Self { compositor, device, asking: Asking::new()?, _queue: queue })
    }
}

struct Pane {
    window: HWND,
    look: Look,
    parts: Vec<RECT>,
    shared: &'static Shared,
    /// At a fraction of its size. Nobody sees the difference once it is blurred, and it is much less work.
    others: Others,
    layers: Option<Layers>,
    root: ContainerVisual,
    _target: DesktopWindowTarget,
}

impl Pane {
    fn new(window: HWND, look: Look) -> Result<Self> {
        let shared = Shared::get()?;
        let interop: ICompositorDesktopInterop = shared.compositor.cast()?;
        // SAFETY: the window lives during the call.
        let target = unsafe { interop.CreateDesktopWindowTarget(window, false)? };
        let root = shared.compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
        target.SetRoot(&root)?;
        let all = in_order();
        let hidden = hidden_from(window, &all);
        let others = Others::new(&shared.asking, &shared.device, screens(), LESS, &desktop(&all), hidden)?;
        let parts = Vec::new();
        let mut pane = Self { window, look, parts, shared, others, layers: None, root, _target: target };
        pane.build(look)?;
        Ok(pane)
    }

    fn build(&mut self, look: Look) -> Result<()> {
        self.look = look;
        let layers = Layers::new(&self.shared.compositor, self)?;
        self.root.Children()?.InsertAtTop(&layers.all)?;
        // Both changes are seen in the same frame.
        let before = self.layers.replace(layers);
        if let Some(before) = &before {
            self.root.Children()?.Remove(&before.all)?;
        }
        self.fit(place_of(self.window))
    }

    /// `at` is where on the screen the inside of the window begins.
    fn fit(&self, at: POINT) -> Result<()> {
        let mut inside = RECT::default();
        // SAFETY: the window lives for as long as its pane.
        unsafe { GetClientRect(self.window, &mut inside)? };
        if let Some(layers) = &self.layers
            && inside.right > 0
            && inside.bottom > 0
        {
            layers.fit(at, inside, &self.parts, screens())?;
        }
        // SAFETY: there is nothing to it.
        unsafe { self.shared.device.Commit() }
    }

    /// Shows everything without these windows, and behind it the desktop.
    fn leave_out(&mut self, windows: Vec<HWND>, desktop: &[HWND]) -> Result<()> {
        let is_other = self.others.show_desktop(&self.shared.asking, &self.shared.device, desktop);
        // Not one before the other, because an error must not keep the desktop from being seen.
        let shown = self.others.show(screens(), windows);
        if is_other || !matches!(shown, Ok(false)) {
            // SAFETY: there is nothing to it.
            unsafe { self.shared.device.Commit()? };
        }
        shown.map(drop)
    }
}

/// How many pixels of the screen become one before they are blurred, in each direction. With more than this, thin lines
/// would flicker.
const LESS: i32 = 4;

/// How the glass is put together, from the back to the front.
struct Layers {
    all: ContainerVisual,
    frosted: Vec<Frosted>,
    margin: i32,
}

impl Layers {
    fn new(compositor: &Compositor, pane: &Pane) -> Result<Self> {
        let look = pane.look;
        let all = compositor.CreateContainerVisual()?;
        let soft = blur("Blur", (look.blur / LESS as f32).max(0.1), given("Screen"));
        let effect = factory(compositor, &through("Through", look.through, soft))?;
        let mut frosted = Vec::new();
        for _ in 0..pane.parts.len().max(1) {
            let part = Frosted::new(compositor, &pane.others.visual, &effect, look.through.toward)?;
            all.Children()?.InsertAtTop(&part.all)?;
            frosted.push(part);
        }
        let margin = (look.blur * 3.).ceil() as i32;
        Ok(Self { all, frosted, margin })
    }

    /// `window` is its inside, and `at` is where on the screen that begins.
    fn fit(&self, at: POINT, window: RECT, parts: &[RECT], screens: RECT) -> Result<()> {
        let size = Vector2 { X: window.right as f32, Y: window.bottom as f32 };
        self.all.SetSize(size)?;
        let parts = if parts.is_empty() { &[window] } else { parts };
        self.frosted.iter().zip(parts).try_for_each(|(frosted, part)| frosted.fit(at, *part, self.margin, screens))
    }
}

/// One part of the window that is frosted glass.
struct Frosted {
    all: SpriteVisual,
    /// The part of the small screen that is behind it, and a little more for the blur.
    screen: CompositionVisualSurface,
    seen: SpriteVisual,
    /// Lies behind that and is never clear. Should Windows show nothing somewhere, one would see through the window there,
    /// sharp shapes and all, right behind words.
    ground: SpriteVisual,
    /// What that is in. Windows closes a visual when the one around it goes, also while somebody still has it.
    around: ContainerVisual,
    soft: CompositionVisualSurface,
}

impl Frosted {
    /// `ground` is how bright the glass is where nothing is behind it.
    fn new(compositor: &Compositor, small: &Visual, effect: &CompositionEffectFactory, ground: f32) -> Result<Self> {
        let screen = compositor.CreateVisualSurface()?;
        screen.SetSourceVisual(small)?;
        let brush = effect.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Screen"), &as_it_is(compositor, &screen)?)?;
        let seen = compositor.CreateSpriteVisual()?;
        seen.SetBrush(&brush)?;
        let gray = (ground.clamp(0., 1.) * 255.).round() as u8;
        let ground = compositor.CreateSpriteVisual()?;
        ground.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 255, R: gray, G: gray, B: gray })?)?;
        let around = compositor.CreateContainerVisual()?;
        around.Children()?.InsertAtTop(&ground)?;
        around.Children()?.InsertAtTop(&seen)?;
        let soft = compositor.CreateVisualSurface()?;
        soft.SetSourceVisual(&around)?;
        let large = compositor.CreateSurfaceBrushWithSurface(&soft)?;
        large.SetStretch(CompositionStretch::Fill)?;
        let all = compositor.CreateSpriteVisual()?;
        all.SetBrush(&large)?;
        Ok(Self { all, screen, seen, ground, around, soft })
    }

    fn fit(&self, at: POINT, part: RECT, margin: i32, screens: RECT) -> Result<()> {
        let less = LESS;
        // There is nothing beyond the screens, and a blur would make that dark. It begins and ends at whole pixels of the
        // small screen, so that what stands still behind a window also does in the glass while that is moved.
        let span = |from: i32, to: i32, first: i32, last: i32| {
            let begin = (from - margin - first).max(0) / less;
            let end = (to + margin - first).min(last - first).div_euclid(less).max(begin + 1);
            (begin as f32, (end - begin) as f32, (from - first) as f32 / less as f32 - begin as f32)
        };
        let (left, width, x) = span(at.x + part.left, at.x + part.right, screens.left, screens.right);
        let (top, height, y) = span(at.y + part.top, at.y + part.bottom, screens.top, screens.bottom);
        let around = Vector2 { X: width, Y: height };
        self.screen.SetSourceOffset(Vector2 { X: left, Y: top })?;
        self.screen.SetSourceSize(around)?;
        self.seen.SetSize(around)?;
        self.ground.SetSize(around)?;
        self.around.SetSize(around)?;
        let size = Vector2 { X: (part.right - part.left) as f32, Y: (part.bottom - part.top) as f32 };
        self.soft.SetSourceOffset(Vector2 { X: x, Y: y })?;
        self.soft.SetSourceSize(Vector2 { X: size.X / less as f32, Y: size.Y / less as f32 })?;
        self.all.SetOffset(Vector3 { X: part.left as f32, Y: part.top as f32, Z: 0. })?;
        self.all.SetSize(size)
    }
}

/// A picture that begins in the upper left corner and is as large as it is.
fn as_it_is(compositor: &Compositor, picture: &CompositionVisualSurface) -> Result<CompositionSurfaceBrush> {
    let brush = compositor.CreateSurfaceBrushWithSurface(picture)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.)?;
    brush.SetVerticalAlignmentRatio(0.)?;
    Ok(brush)
}

/// Where all screens are together.
fn screens() -> RECT {
    // SAFETY: only asks.
    let [left, top, width, height] = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN]
        .map(|what| unsafe { GetSystemMetrics(what) });
    RECT { left, top, right: left + width, bottom: top + height }
}

/// Where on the screen the inside of a window begins.
fn place_of(window: HWND) -> POINT {
    let mut at = POINT::default();
    // SAFETY: only asks, and leaves the place as it is if the window is gone.
    let _ = unsafe { ClientToScreen(window, &mut at) };
    at
}

/// A window on the desktop.
#[derive(Clone, Copy)]
struct Other {
    window: HWND,
    is_visible: bool,
    /// Whether it is glass, too, and whether another program has made it.
    is_glass: bool,
    is_foreign: bool,
}

/// What a window made of glass says about itself, so that other programs of ours know as well.
const IS_GLASS: PCWSTR = w!("hub-glass");

/// All windows on the desktop from the front to the back.
fn in_order() -> Vec<Other> {
    const MOST: usize = 4096;
    // SAFETY: only asks. The order can change in between, so this ends after a while in any case.
    let first = unsafe { GetTopWindow(None) }.ok();
    let next = |window: &HWND| unsafe { GetWindow(*window, GW_HWNDNEXT) }.ok();
    let windows = std::iter::successors(first, next).take(MOST);
    // SAFETY: all of these only ask, and say no if the window is gone.
    let look = |window| unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        Other {
            window,
            is_visible: IsWindowVisible(window).as_bool(),
            is_glass: !GetPropW(window, IS_GLASS).is_invalid(),
            is_foreign: process != GetCurrentProcessId(),
        }
    };
    windows.map(look).collect()
}

/// What the glass of a window doesn't show: itself and all that are in front of it. Nobody sees those through it, and next
/// to them they would shine through as if they were behind it.
///
/// Two panes must never show each other, because that would have no end. In this program all of them hear about a new order
/// at the same time, see [`look_again`], but another program can be a moment late. So its glass is left out everywhere.
fn hidden_from(window: HWND, all: &[Other]) -> Vec<HWND> {
    let place = all.iter().position(|other| other.window == window).unwrap_or(0);
    let is_hidden = |(at, other): &(usize, &Other)| match at.cmp(&place) {
        Ordering::Less => other.is_visible || other.is_glass,
        Ordering::Equal => false,
        Ordering::Greater => other.is_glass && other.is_foreign,
    };
    let hidden = all.iter().enumerate().filter(is_hidden).map(|(_, other)| other.window);
    std::iter::once(window).chain(hidden).collect()
}

/// The windows that the wallpaper and the icons are in, from the back to the front. It is one or more, depending on the
/// version of Windows.
fn desktop(all: &[Other]) -> Vec<HWND> {
    let is_desktop = |other: &&Other| {
        let mut name = [0; 16];
        // SAFETY: only asks.
        let length = unsafe { GetClassNameW(other.window, &mut name) } as usize;
        let name = String::from_utf16_lossy(&name[..length]);
        other.is_visible && matches!(name.as_str(), "Progman" | "WorkerW")
    };
    all.iter().rev().filter(is_desktop).map(|other| other.window).collect()
}

/// Has to happen when windows have changed their order, or there are others. First each pane leaves out more, and only then
/// less, so that never two of them show each other.
fn look_again() {
    let panes: Vec<_> = PANES.with_borrow(|panes| panes.iter().filter_map(Weak::upgrade).collect());
    let all = in_order();
    let desktop = desktop(&all);
    for is_first in [true, false] {
        for pane in &panes {
            let Ok(mut pane) = pane.try_borrow_mut() else { continue };
            let mut hidden = hidden_from(pane.window, &all);
            if is_first {
                let before = pane.others.without.iter().filter(|window| !hidden.contains(window));
                hidden.extend(before.copied().collect::<Vec<_>>());
            }
            let _ = pane.leave_out(hidden, &desktop);
        }
    }
}

const SUBCLASS: usize = 0x676c_6173;

/// Hears what happens to a window before it does itself.
unsafe extern "system" fn listen(window: HWND, message: u32, a: WPARAM, b: LPARAM, _: usize, pane: usize) -> LRESULT {
    // SAFETY: `ScreenGlass` takes this function away from the window before the pane goes.
    let pane = unsafe { &*(pane as *const RefCell<Pane>) };
    let done = match message {
        // The picture moves before the window does, so that both are at the new place in the same frame.
        WM_WINDOWPOSCHANGING => pane.try_borrow().map_or(Ok(()), |pane| {
            // SAFETY: that is what comes with this message.
            let wanted = unsafe { &*(b.0 as *const WINDOWPOS) };
            let mut now = RECT::default();
            // SAFETY: only asks.
            if wanted.flags.contains(SWP_NOMOVE) || unsafe { GetWindowRect(window, &mut now) }.is_err() {
                return Ok(());
            }
            let at = place_of(window);
            pane.fit(POINT { x: at.x + wanted.x - now.left, y: at.y + wanted.y - now.top })
        }),
        WM_WINDOWPOSCHANGED => {
            // SAFETY: that is what comes with this message.
            if !unsafe { &*(b.0 as *const WINDOWPOS) }.flags.contains(SWP_NOZORDER) {
                look_again();
            }
            pane.try_borrow().map_or(Ok(()), |pane| pane.fit(place_of(window)))
        }
        WM_DISPLAYCHANGE => {
            look_again();
            pane.try_borrow().map_or(Ok(()), |pane| pane.fit(place_of(window)))
        }
        // SAFETY: takes away what `ScreenGlass::new` has added.
        WM_NCDESTROY => unsafe { RemoveWindowSubclass(window, Some(listen), SUBCLASS) }.ok(),
        _ => Ok(()),
    };
    if let Err(error) = done {
        // There is nobody to tell, and the next message tries again.
        debug_assert!(false, "the glass of a window: {error}");
    }
    // SAFETY: passes on what has come.
    unsafe { DefSubclassProc(window, message, a, b) }
}

/// Windows have changed their order, or there are others.
unsafe extern "system" fn on_other_order(_: HWINEVENTHOOK, event: u32, of: HWND, _: i32, _: i32, _: u32, _: u32) {
    // Everything that has parts tells about their order. Windows are the parts of the desktop.
    // SAFETY: only asks.
    if event == EVENT_OBJECT_REORDER && of != unsafe { GetDesktopWindow() } {
        return;
    }
    look_again();
}
