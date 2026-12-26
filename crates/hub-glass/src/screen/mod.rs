//! Makes a whole window out of glass: the desktop and other windows are seen through it, soft in the middle, and clear
//! and bent at its round edge.
//!
//! Windows does all of that while it puts together the screen, so it is live, it goes along when the window is moved,
//! and nobody records anything. It lies below what the window draws. The window has to leave out what should be seen
//! through, and adds the tone and the light on the edge itself.
//!
//! This rests on functions that Windows has for itself, see [`private`]. Where one of them is missing there is an error,
//! and the window needs something else to lie on.
#![allow(unsafe_code)]

mod effects;
mod private;
mod rim;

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
            CompositionGradientBrush, CompositionMappingMode, CompositionRoundedRectangleGeometry, CompositionStretch,
            CompositionSurfaceBrush, CompositionVisualSurface, Compositor, ContainerVisual,
            Desktop::DesktopWindowTarget, SpriteVisual, Visual,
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
            HiDpi::GetDpiForWindow,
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
    private::Others,
    rim::{Rim, as_it_is},
};
use crate::{Edge, Through};

/// How the glass of a window looks. Lengths are in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How round the corners are. A window without round corners has no round edge.
    pub radius: f32,
    pub edge: Edge,
    /// How soft what is behind becomes, as the standard deviation of a blur. There is less of it at the edge.
    pub blur: f32,
    /// What the glass does to light and colors. There is less of that at the edge, too.
    pub through: Through,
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
        Ok(Self(pane))
    }

    pub fn change(&self, look: Look) -> Result<()> {
        let mut pane = self.0.borrow_mut();
        if pane.look == look { Ok(()) } else { pane.build(look) }
    }
}

impl Drop for ScreenGlass {
    fn drop(&mut self) {
        let window = self.0.borrow().window;
        crate::set_radius(window.0 as isize, 0.);
        // SAFETY: takes away what `new` has added. It may have gone with the window already.
        let _ = unsafe { RemoveWindowSubclass(window, Some(listen), SUBCLASS) };
        // SAFETY: the same.
        let _ = unsafe { RemovePropW(window, IS_GLASS) };
        PANES.with_borrow_mut(|panes| {
            panes.retain(|pane| pane.upgrade().is_some_and(|pane| !Rc::ptr_eq(&pane, &self.0)))
        });
    }
}

/// What all windows on this thread share.
struct Shared {
    compositor: Compositor,
    device: IDCompositionDesktopDevice,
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
        Ok(Self { compositor, device, _queue: queue })
    }
}

struct Pane {
    window: HWND,
    look: Look,
    shared: Rc<Shared>,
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
        let others = Others::new(&shared.device, screens(), hidden_from(window, &in_order()))?;
        let mut pane = Self { window, look, shared, others, layers: None, root, _target: target };
        pane.build(look)?;
        Ok(pane)
    }

    fn build(&mut self, look: Look) -> Result<()> {
        self.look = look;
        crate::set_radius(self.window.0 as isize, look.radius);
        // SAFETY: only asks.
        let unit = unsafe { GetDpiForWindow(self.window) } as f32 / 96.;
        let layers = Layers::new(&self.shared, &self.others.visual, look, unit)?;
        let children = self.root.Children()?;
        children.RemoveAll()?;
        children.InsertAtTop(&layers.all)?;
        self.layers = Some(layers);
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
            layers.fit(at, (inside.right, inside.bottom), screens())?;
        }
        // SAFETY: there is nothing to it.
        unsafe { self.shared.device.Commit() }
    }

    /// Shows everything without these windows.
    fn leave_out(&mut self, windows: Vec<HWND>) -> Result<()> {
        if self.others.show(screens(), windows)? {
            // SAFETY: there is nothing to it.
            unsafe { self.shared.device.Commit()? };
        }
        Ok(())
    }
}

/// How the glass is put together, from the back to the front.
struct Layers {
    all: ContainerVisual,
    glass: ContainerVisual,
    /// As large as the window, and with its corners.
    shape: CompositionRoundedRectangleGeometry,
    /// What Windows shows of the window, whose corners are less round.
    cut: CompositionRoundedRectangleGeometry,
    rim: Option<Rim>,
    /// The part of the screen that is behind the window, and a little more for the blur.
    screen: CompositionVisualSurface,
    margin: i32,
    seen: SpriteVisual,
    /// What that is in. Windows closes a visual when the one around it goes, also while somebody still has it.
    _around: ContainerVisual,
    soft: CompositionVisualSurface,
    middle: Middle,
}

impl Layers {
    fn new(shared: &Shared, others: &Visual, look: Look, unit: f32) -> Result<Self> {
        let compositor = &shared.compositor;
        let all = compositor.CreateContainerVisual()?;
        let glass = compositor.CreateContainerVisual()?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        shape.SetCornerRadius(Vector2 { X: look.radius, Y: look.radius })?;
        let band = if look.radius > 0. { look.edge.width } else { 0. };
        let cut = compositor.CreateRoundedRectangleGeometry()?;
        cut.SetOffset(Vector2 { X: FRAME, Y: 0. })?;
        cut.SetCornerRadius(Vector2 { X: ROUND * unit, Y: ROUND * unit })?;
        let mut rim = None;
        if band >= 1. {
            glass.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
            let edge = Rim::new(compositor, others, &look)?;
            glass.Children()?.InsertAtTop(&edge.all)?;
            // Outside of our corners is the screen as it is, over what Windows draws at the top of a window by itself.
            let outside = compositor.CreateContainerVisual()?;
            outside.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
            outside.SetClip(&compositor.CreateGeometricClipWithGeometry(&cut)?)?;
            let clear = compositor.CreateSpriteVisual()?;
            clear.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
            clear.SetBrush(&as_it_is(compositor, &edge.behind)?)?;
            outside.Children()?.InsertAtTop(&clear)?;
            for corner in shadows(compositor, look.radius, look.shadow)? {
                outside.Children()?.InsertAtTop(&corner)?;
            }
            all.Children()?.InsertAtTop(&outside)?;
            rim = Some(edge);
        }
        all.Children()?.InsertAtTop(&glass)?;

        let screen = compositor.CreateVisualSurface()?;
        screen.SetSourceVisual(others)?;
        let effect = through("Through", look.through, blur("Blur", look.blur.max(0.1), given("Screen")));
        let brush = factory(compositor, &effect)?.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Screen"), &as_it_is(compositor, &screen)?)?;
        let seen = compositor.CreateSpriteVisual()?;
        seen.SetBrush(&brush)?;
        // A picture of something begins where that begins, but this begins somewhere around the window.
        let around = compositor.CreateContainerVisual()?;
        around.Children()?.InsertAtTop(&seen)?;
        let soft = compositor.CreateVisualSurface()?;
        soft.SetSourceVisual(&around)?;
        let middle = Middle::new(compositor, &soft, look.radius.max(band), band)?;
        glass.Children()?.InsertAtTop(&middle.all)?;
        let margin = (look.blur * 3.).ceil() as i32;
        Ok(Self { all, glass, shape, cut, rim, screen, margin, seen, _around: around, soft, middle })
    }

    fn fit(&self, at: POINT, (width, height): (i32, i32), screens: RECT) -> Result<()> {
        let size = Vector2 { X: width as f32, Y: height as f32 };
        let on_screens = |x: i32, y: i32| Vector2 { X: (x - screens.left) as f32, Y: (y - screens.top) as f32 };
        // There is nothing beyond the screens, and a blur would make that dark.
        let left = (at.x - self.margin).max(screens.left);
        let top = (at.y - self.margin).max(screens.top);
        let right = (at.x + width + self.margin).min(screens.right).max(left + 1);
        let bottom = (at.y + height + self.margin).min(screens.bottom).max(top + 1);
        let around = Vector2 { X: (right - left) as f32, Y: (bottom - top) as f32 };
        self.screen.SetSourceOffset(on_screens(left, top))?;
        self.screen.SetSourceSize(around)?;
        self.seen.SetOffset(Vector3 { X: (left - at.x) as f32, Y: (top - at.y) as f32, Z: 0. })?;
        self.seen.SetSize(around)?;
        self.soft.SetSourceSize(size)?;
        self.all.SetSize(size)?;
        self.glass.SetSize(size)?;
        self.shape.SetSize(size)?;
        self.cut.SetSize(Vector2 { X: (size.X - 2. * FRAME).max(0.), Y: (size.Y - FRAME).max(0.) })?;
        self.middle.fit(size)?;
        self.rim.as_ref().map_or(Ok(()), |rim| rim.fit(on_screens(at.x, at.y), size))
    }
}

/// How round Windows makes the corners of what it shows of a window, in units. It says 8, but 6 is what it does, which is
/// measured with 1.5 pixels for each unit.
const ROUND: f32 = 6.;
/// How many pixels on the left, on the right and at the bottom are already in the shadow that Windows draws.
const FRAME: f32 = 1.;

/// Windows cuts the corners of a window less than ours are round, and its shadow begins only there. This is the shadow
/// between the two, as dark as the one that it goes on with.
fn shadows(compositor: &Compositor, radius: f32, much: f32) -> Result<Vec<SpriteVisual>> {
    /// How dark it is right at the glass and at the corner of the window, above and below.
    const ABOVE: [f32; 2] = [0.07, 0.045];
    const BELOW: [f32; 2] = [0.18, 0.14];
    let corners = [(0., 0., ABOVE), (1., 0., ABOVE), (0., 1., BELOW), (1., 1., BELOW)];
    let made = corners.into_iter().map(|(right, down, dark)| {
        let middle = |far: f32| radius * (1. - far);
        let brush = compositor.CreateRadialGradientBrush()?;
        brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        brush.SetEllipseCenter(Vector2 { X: middle(right), Y: middle(down) })?;
        let corner = radius * std::f32::consts::SQRT_2;
        brush.SetEllipseRadius(Vector2 { X: corner, Y: corner })?;
        for (place, dark) in [(1. / std::f32::consts::SQRT_2, dark[0]), (1., dark[1])] {
            let color = Color { A: (dark * much * 255.) as u8, R: 0, G: 0, B: 0 };
            brush.ColorStops()?.Append(&compositor.CreateColorGradientStopWithOffsetAndColor(place, color)?)?;
        }
        let sprite = compositor.CreateSpriteVisual()?;
        sprite.SetSize(Vector2 { X: radius, Y: radius })?;
        sprite.SetOffset(Vector3 { X: -radius * right, Y: -radius * down, Z: 0. })?;
        sprite.SetRelativeOffsetAdjustment(Vector3 { X: right, Y: down, Z: 0. })?;
        sprite.SetBrush(&brush)?;
        Ok(sprite)
    });
    made.collect()
}

/// The soft part of the glass. Towards the edge there is less and less of it.
struct Middle {
    all: ContainerVisual,
    /// Each piece shows its part of the same picture, from this share of the window on.
    pieces: Vec<(CompositionSurfaceBrush, Vector2, Vector2)>,
}

impl Middle {
    /// The edge is `band` wide and goes around the corners in a curve with this radius. There is none with 0.
    fn new(compositor: &Compositor, soft: &CompositionVisualSurface, radius: f32, band: f32) -> Result<Self> {
        let all = compositor.CreateContainerVisual()?;
        all.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
        let mut pieces = Vec::new();
        // Start and length of each third, in pixels and as a share of the window.
        let corner = if band > 0. { radius } else { 0. };
        let thirds = [(0., 0., corner, 0.), (corner, 0., -2. * corner, 1.), (-corner, 1., corner, 0.)];
        for (row, (top, top_share, height, height_share)) in thirds.into_iter().enumerate() {
            for (column, (left, left_share, width, width_share)) in thirds.into_iter().enumerate() {
                let is_middle = (row, column) == (1, 1);
                if corner <= 0. && !is_middle {
                    continue;
                }
                let picture = as_it_is(compositor, soft)?;
                let sprite = compositor.CreateSpriteVisual()?;
                sprite.SetOffset(Vector3 { X: left, Y: top, Z: 0. })?;
                sprite.SetRelativeOffsetAdjustment(Vector3 { X: left_share, Y: top_share, Z: 0. })?;
                sprite.SetSize(Vector2 { X: width, Y: height })?;
                sprite.SetRelativeSizeAdjustment(Vector2 { X: width_share, Y: height_share })?;
                if is_middle {
                    sprite.SetBrush(&picture)?;
                } else {
                    let brush = compositor.CreateMaskBrush()?;
                    brush.SetSource(&picture)?;
                    brush.SetMask(&fade(compositor, [column, row], radius, band)?)?;
                    sprite.SetBrush(&brush)?;
                }
                all.Children()?.InsertAtTop(&sprite)?;
                pieces.push((picture, Vector2 { X: left, Y: top }, Vector2 { X: left_share, Y: top_share }));
            }
        }
        Ok(Self { all, pieces })
    }

    fn fit(&self, size: Vector2) -> Result<()> {
        for (picture, from, share) in &self.pieces {
            picture.SetOffset(Vector2 { X: -(from.X + share.X * size.X), Y: -(from.Y + share.Y * size.Y) })?;
        }
        Ok(())
    }
}

/// How much there is of the soft part in one of the outer pieces: nothing at the very edge, and all of it where the glass
/// is flat. Each of `at` is 0, 1 or 2, from left to right and from top to bottom.
fn fade(compositor: &Compositor, at: [usize; 2], radius: f32, band: f32) -> Result<CompositionSurfaceBrush> {
    let is_corner = !at.contains(&1);
    let brush: CompositionGradientBrush = if is_corner {
        // Around the middle of the corner.
        let brush = compositor.CreateRadialGradientBrush()?;
        let middle = |at| if at == 0 { radius } else { 0. };
        brush.SetEllipseCenter(Vector2 { X: middle(at[0]), Y: middle(at[1]) })?;
        brush.SetEllipseRadius(Vector2 { X: radius, Y: radius })?;
        brush.cast()?
    } else {
        // From the inside to the outside.
        let brush = compositor.CreateLinearGradientBrush()?;
        let [from, to] = [0., radius].map(|outward| {
            let place = |at| match at {
                0 => radius - outward,
                1 => 0.,
                _ => outward,
            };
            Vector2 { X: place(at[0]), Y: place(at[1]) }
        });
        brush.SetStartPoint(from)?;
        brush.SetEndPoint(to)?;
        brush.cast()?
    };
    brush.SetMappingMode(CompositionMappingMode::Absolute)?;
    const STEPS: usize = 6;
    for step in 0..=STEPS {
        let share = step as f32 / STEPS as f32;
        let much = 1. - share * share * (3. - 2. * share);
        let color = Color { A: (much * 255.) as u8, R: 255, G: 255, B: 255 };
        let place = 1. - band / radius * (1. - share);
        brush.ColorStops()?.Append(&compositor.CreateColorGradientStopWithOffsetAndColor(place, color)?)?;
    }
    // Only a picture can say how much there is of another.
    let sprite = compositor.CreateSpriteVisual()?;
    let size = Vector2 { X: radius, Y: radius };
    sprite.SetSize(size)?;
    sprite.SetBrush(&brush)?;
    let picture = compositor.CreateVisualSurface()?;
    picture.SetSourceVisual(&sprite)?;
    picture.SetSourceSize(size)?;
    let picture = compositor.CreateSurfaceBrushWithSurface(&picture)?;
    picture.SetStretch(CompositionStretch::Fill)?;
    Ok(picture)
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
