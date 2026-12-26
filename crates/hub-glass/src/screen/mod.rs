//! Frosted glass for parts of a window, such as its sidebar: the desktop and other windows shine through it as soft colors.
//! It also makes the corners of a window rounder than Windows does.
//!
//! Windows does all of that while it puts together the screen, so it is live, it goes along when the window is moved,
//! and nobody records anything. It lies below what the window draws. The window has to leave out what should be seen
//! through, and draws the line around itself.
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
            CompositionBrush, CompositionEffectFactory, CompositionLinearGradientBrush, CompositionMappingMode,
            CompositionRoundedRectangleGeometry, CompositionStretch, CompositionSurfaceBrush, CompositionVisualSurface,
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
            Dwm::DwmExtendFrameIntoClientArea,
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
            Controls::MARGINS,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, GW_HWNDNEXT, GetClientRect, GetDesktopWindow, GetPropW,
                GetSystemMetrics, GetTopWindow, GetWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
                RemovePropW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOMOVE,
                SWP_NOZORDER, SetPropW, WINDOWPOS, WINEVENT_OUTOFCONTEXT, WM_DISPLAYCHANGE, WM_NCDESTROY,
                WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING,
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
    /// How round the corners are.
    pub radius: f32,
    /// How soft what is behind becomes, as the standard deviation of a blur.
    pub blur: f32,
    /// What the glass does to light and colors.
    pub through: Through,
    /// Whether Windows draws it as a dark window, whose shadow is stronger.
    pub is_dark: bool,
    /// How dark the shadow is in its corners, where 1 goes with the one that Windows gives to the window in use.
    pub shadow: f32,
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
        // Windows draws one row of its title bar at the top. Where it rounds the corners, that would be seen through ours.
        // With a frame below that row it leaves out the title bar.
        frame_below(window, 1)?;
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
        crate::set_radius(window.0 as isize, 0.);
        // The window may be gone already.
        let _ = frame_below(window, 0);
        // SAFETY: takes away what `new` has added. It may have gone with the window already.
        let _ = unsafe { RemoveWindowSubclass(window, Some(listen), SUBCLASS) };
        // SAFETY: the same.
        let _ = unsafe { RemovePropW(window, IS_GLASS) };
        PANES.with_borrow_mut(|panes| {
            panes.retain(|pane| pane.upgrade().is_some_and(|pane| !Rc::ptr_eq(&pane, &self.0)))
        });
    }
}

/// How many pixels the frame that Windows draws goes below the top of what the window draws. On the other sides it would be
/// seen as a line.
fn frame_below(window: HWND, far: i32) -> Result<()> {
    let sides = MARGINS { cyTopHeight: far, ..Default::default() };
    // SAFETY: only reads the numbers.
    unsafe { DwmExtendFrameIntoClientArea(window, &sides) }
}

/// What all windows on this thread share.
struct Shared {
    compositor: Compositor,
    device: IDCompositionDesktopDevice,
    asking: Asking,
    _queue: Option<DispatcherQueueController>,
}

thread_local! {
    static SHARED: OnceCell<Rc<Shared>> = const { OnceCell::new() };
    static PANES: RefCell<Vec<Weak<RefCell<Pane>>>> = const { RefCell::new(Vec::new()) };
}

impl Shared {
    fn get() -> Result<Rc<Self>> {
        SHARED.with(|shared| {
            if let Some(shared) = shared.get() {
                return Ok(shared.clone());
            }
            let made = Rc::new(Self::new()?);
            Ok(shared.get_or_init(|| made).clone())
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
    shared: Rc<Shared>,
    others: Others,
    /// The same at a fraction of its size. Nobody sees the difference once it is blurred, and it is much less work.
    small: Others,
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
        let hidden = hidden_from(window, &in_order());
        let picture = |less| Others::new(&shared.asking, &shared.device, screens(), less, hidden.clone());
        let (others, small) = (picture(1)?, picture(LESS)?);
        let parts = Vec::new();
        let mut pane = Self { window, look, parts, shared, others, small, layers: None, root, _target: target };
        pane.build(look)?;
        Ok(pane)
    }

    fn build(&mut self, look: Look) -> Result<()> {
        self.look = look;
        crate::set_radius(self.window.0 as isize, look.radius);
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

    /// Shows everything without these windows.
    fn leave_out(&mut self, windows: Vec<HWND>) -> Result<()> {
        // Both have to know.
        if self.small.show(screens(), windows.clone())? | self.others.show(screens(), windows)? {
            // SAFETY: there is nothing to it.
            unsafe { self.shared.device.Commit()? };
        }
        Ok(())
    }
}

/// How many pixels of the screen become one before they are blurred, in each direction. With more than this, thin lines
/// would flicker.
const LESS: i32 = 4;

/// How the glass is put together, from the back to the front.
struct Layers {
    all: ContainerVisual,
    glass: ContainerVisual,
    /// As large as the window, and with its corners.
    shape: CompositionRoundedRectangleGeometry,
    corners: Vec<Corner>,
    frosted: Vec<Frosted>,
    margin: i32,
}

impl Layers {
    fn new(compositor: &Compositor, pane: &Pane) -> Result<Self> {
        let look = pane.look;
        let all = compositor.CreateContainerVisual()?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        shape.SetCornerRadius(Vector2 { X: look.radius, Y: look.radius })?;
        let glass = compositor.CreateContainerVisual()?;
        let mut corners = Vec::new();
        if look.radius > 0. {
            glass.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
            let outside = compositor.CreateContainerVisual()?;
            outside.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
            // Windows cuts its own corners off all of this. If we did it as well, both would leave a little of what is below
            // on the same pixels, such as the buttons that Windows draws there.
            outside.SetClip(&compositor.CreateInsetClipWithInsets(FRAME, 0., FRAME, FRAME)?)?;
            for at in [[0., 0.], [1., 0.], [0., 1.], [1., 1.]] {
                let corner = Corner::new(compositor, &pane.others.visual, at, &look)?;
                outside.Children()?.InsertAtTop(&corner.all)?;
                corners.push(corner);
            }
            all.Children()?.InsertAtTop(&outside)?;
        }
        all.Children()?.InsertAtTop(&glass)?;

        let soft = blur("Blur", (look.blur / LESS as f32).max(0.1), given("Screen"));
        let effect = factory(compositor, &through("Through", look.through, soft))?;
        let mut frosted = Vec::new();
        for _ in 0..pane.parts.len().max(1) {
            let part = Frosted::new(compositor, &pane.small.visual, &effect)?;
            glass.Children()?.InsertAtTop(&part.all)?;
            frosted.push(part);
        }
        let margin = (look.blur * 3.).ceil() as i32;
        Ok(Self { all, glass, shape, corners, frosted, margin })
    }

    /// `window` is its inside, and `at` is where on the screen that begins.
    fn fit(&self, at: POINT, window: RECT, parts: &[RECT], screens: RECT) -> Result<()> {
        let size = Vector2 { X: window.right as f32, Y: window.bottom as f32 };
        self.all.SetSize(size)?;
        self.glass.SetSize(size)?;
        self.shape.SetSize(size)?;
        let on_screens = Vector2 { X: (at.x - screens.left) as f32, Y: (at.y - screens.top) as f32 };
        self.corners.iter().try_for_each(|corner| corner.fit(on_screens, size))?;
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
    /// What that is in. Windows closes a visual when the one around it goes, also while somebody still has it.
    around: ContainerVisual,
    soft: CompositionVisualSurface,
}

impl Frosted {
    fn new(compositor: &Compositor, small: &Visual, effect: &CompositionEffectFactory) -> Result<Self> {
        let screen = compositor.CreateVisualSurface()?;
        screen.SetSourceVisual(small)?;
        let brush = effect.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Screen"), &as_it_is(compositor, &screen)?)?;
        let seen = compositor.CreateSpriteVisual()?;
        seen.SetBrush(&brush)?;
        let around = compositor.CreateContainerVisual()?;
        around.Children()?.InsertAtTop(&seen)?;
        let soft = compositor.CreateVisualSurface()?;
        soft.SetSourceVisual(&around)?;
        let large = compositor.CreateSurfaceBrushWithSurface(&soft)?;
        large.SetStretch(CompositionStretch::Fill)?;
        let all = compositor.CreateSpriteVisual()?;
        all.SetBrush(&large)?;
        Ok(Self { all, screen, seen, around, soft })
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
        self.around.SetSize(around)?;
        let size = Vector2 { X: (part.right - part.left) as f32, Y: (part.bottom - part.top) as f32 };
        self.soft.SetSourceOffset(Vector2 { X: x, Y: y })?;
        self.soft.SetSourceSize(Vector2 { X: size.X / less as f32, Y: size.Y / less as f32 })?;
        self.all.SetOffset(Vector3 { X: part.left as f32, Y: part.top as f32, Z: 0. })?;
        self.all.SetSize(size)
    }
}

/// What is outside of our round corner and still inside of the one that Windows cuts: the screen as it is, over what
/// Windows draws at the top of a window by itself, and the shadow of the window.
struct Corner {
    all: ContainerVisual,
    /// Which one it is, from the left and from the top.
    at: [f32; 2],
    behind: CompositionVisualSurface,
    radius: f32,
}

impl Corner {
    fn new(compositor: &Compositor, others: &Visual, at: [f32; 2], look: &Look) -> Result<Self> {
        let [right, down] = at;
        let radius = look.radius;
        let size = Vector2 { X: radius, Y: radius };
        let all = compositor.CreateContainerVisual()?;
        all.SetSize(size)?;
        all.SetOffset(Vector3 { X: -radius * right, Y: -radius * down, Z: 0. })?;
        all.SetRelativeOffsetAdjustment(Vector3 { X: right, Y: down, Z: 0. })?;
        let behind = compositor.CreateVisualSurface()?;
        behind.SetSourceVisual(others)?;
        behind.SetSourceSize(size)?;
        for brush in [as_it_is(compositor, &behind)?.cast()?, shadow(compositor, at, look)?.cast::<CompositionBrush>()?]
        {
            let sprite = compositor.CreateSpriteVisual()?;
            sprite.SetSize(size)?;
            sprite.SetBrush(&brush)?;
            all.Children()?.InsertAtTop(&sprite)?;
        }
        Ok(Self { all, at, behind, radius })
    }

    fn fit(&self, window: Vector2, size: Vector2) -> Result<()> {
        let [right, down] = self.at;
        let from = |begin, length, end| begin + (length - self.radius) * end;
        self.behind.SetSourceOffset(Vector2 { X: from(window.X, size.X, right), Y: from(window.Y, size.Y, down) })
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

/// How many pixels on the left, on the right and at the bottom are already in the shadow that Windows draws.
const FRAME: f32 = 1.;

/// Windows cuts the corners of a window less than ours are round, and its shadow begins only there. This is the shadow
/// between the two, as dark as the one that it goes on with.
fn shadow(compositor: &Compositor, [right, down]: [f32; 2], look: &Look) -> Result<CompositionLinearGradientBrush> {
    /// How dark it is where our corner begins above or below, in the middle of it, and where it ends at the side. Measured
    /// with 1.5 pixels for each unit, at a window in use.
    const ABOVE: [f32; 3] = [0.082, 0.077, 0.101];
    const BELOW: [f32; 3] = [0.241, 0.211, 0.204];
    const ABOVE_DARK: [f32; 3] = [0.196, 0.17, 0.243];
    const BELOW_DARK: [f32; 3] = [0.49, 0.41, 0.42];
    let radius = look.radius;
    let brush = compositor.CreateLinearGradientBrush()?;
    brush.SetMappingMode(CompositionMappingMode::Absolute)?;
    brush.SetStartPoint(Vector2 { X: radius * (1. - right), Y: radius * down })?;
    brush.SetEndPoint(Vector2 { X: radius * right, Y: radius * (1. - down) })?;
    let darkness = match (down > 0., look.is_dark) {
        (false, false) => ABOVE,
        (true, false) => BELOW,
        (false, true) => ABOVE_DARK,
        (true, true) => BELOW_DARK,
    };
    for (place, dark) in [0., 0.5, 1.].into_iter().zip(darkness) {
        let color = Color { A: (dark * look.shadow * 255.).round() as u8, R: 0, G: 0, B: 0 };
        brush.ColorStops()?.Append(&compositor.CreateColorGradientStopWithOffsetAndColor(place, color)?)?;
    }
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

/// Has to happen when windows have changed their order, or there are others. First each pane leaves out more, and only then
/// less, so that never two of them show each other.
fn look_again() {
    let panes: Vec<_> = PANES.with_borrow(|panes| panes.iter().filter_map(Weak::upgrade).collect());
    let all = in_order();
    for is_first in [true, false] {
        for pane in &panes {
            let Ok(mut pane) = pane.try_borrow_mut() else { continue };
            let mut hidden = hidden_from(pane.window, &all);
            if is_first {
                let before = pane.others.without.iter().filter(|window| !hidden.contains(window));
                hidden.extend(before.copied().collect::<Vec<_>>());
            }
            let _ = pane.leave_out(hidden);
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
