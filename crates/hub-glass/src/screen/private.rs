//! How Windows shows other windows live, such as in the small previews of the taskbar. There are no documents about it.
//! ADeltaX has found out how it works (blog.adeltax.com), and it has been the same since the first Windows 11.
//!
//! No program gets to see the picture: Windows puts it together while it puts together the screen.

#![allow(non_snake_case, reason = "Windows names its functions this way")]

use std::ffi::c_void;

use windows::{
    UI::Composition::{Compositor, Visual},
    Win32::{
        Foundation::{E_NOTIMPL, HMODULE, HWND, RECT, SIZE},
        Graphics::{
            Direct2D::ID2D1Device,
            DirectComposition::{IDCompositionDesktopDevice, IDCompositionVisual2},
            Dwm::DwmUnregisterThumbnail,
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
    core::{BOOL, Error, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCSTR, Result, interface, s, w},
};

#[interface("22118adf-23f1-4801-bcfa-66cbf48cc51b")]
unsafe trait IInteropCompositorFactoryPartner: IUnknown {
    // The three that every class of the Windows Runtime begins with.
    unsafe fn GetIids(&self, count: *mut u32, ids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn CreateInteropCompositor(
        &self,
        device: *mut c_void,
        callback: *mut c_void,
        wanted: *const GUID,
        made: *mut *mut c_void,
    ) -> HRESULT;
}

/// A compositor that also takes visuals of DirectComposition. What is changed in it is seen once its device commits.
pub fn compositor(device: &ID2D1Device) -> Result<(Compositor, IDCompositionDesktopDevice)> {
    let factory = windows::core::factory::<Compositor, IInteropCompositorFactoryPartner>()?;
    let mut made = std::ptr::null_mut();
    // SAFETY: the device lives during the call, nobody has to be called back, and what comes is the class asked for.
    let compositor = unsafe {
        factory.CreateInteropCompositor(device.as_raw(), std::ptr::null_mut(), &Compositor::IID, &mut made).ok()?;
        Compositor::from_raw(made)
    };
    let device = compositor.cast()?;
    Ok((compositor, device))
}

type Create = unsafe extern "system" fn(HWND, *mut c_void, *mut *mut c_void, *mut isize) -> HRESULT;
type Update =
    unsafe extern "system" fn(isize, *const HWND, u32, *const HWND, u32, *const RECT, *const SIZE, u32) -> HRESULT;

/// Everything on the screen without some windows, as something that can be put into a window.
pub struct Others {
    pub visual: Visual,
    thumbnail: isize,
    update: Update,
    area: RECT,
    less: i32,
    pub without: Vec<HWND>,
}

impl Others {
    /// `area` is what is seen of the screen, and `less` is how many pixels of it become one in each direction.
    pub fn new(
        asking: &Asking,
        device: &IDCompositionDesktopDevice,
        area: RECT,
        less: i32,
        without: Vec<HWND>,
    ) -> Result<Self> {
        // DwmpCreateSharedMultiWindowVisual and DwmpUpdateSharedMultiWindowVisual, which have only numbers.
        // SAFETY: this is how both look since the first Windows 11, and nobody comes here on anything older.
        let (create, update) = unsafe {
            let library = LoadLibraryW(w!("dwmapi.dll"))?;
            let create = std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(numbered(library, 163)?);
            (create, std::mem::transmute::<unsafe extern "system" fn() -> isize, Update>(numbered(library, 164)?))
        };
        let (mut seen, mut thumbnail) = (std::ptr::null_mut(), 0);
        // SAFETY: both the window and the device live during the calls, and the visual that comes is ours.
        let visual = unsafe {
            create(asking.0, device.as_raw(), &mut seen, &mut thumbnail).ok()?;
            let seen = IDCompositionVisual2::from_raw(seen);
            // Only a visual that this device has made can be asked for its size.
            let around = device.CreateVisual()?;
            around.AddVisual(&seen, true, None)?;
            around.cast::<Visual>()?
        };
        let others = Self { visual, thumbnail, update, area, less, without };
        others.tell()?;
        Ok(others)
    }

    /// Whether something had to change.
    pub fn show(&mut self, area: RECT, without: Vec<HWND>) -> Result<bool> {
        if self.area == area && self.without == without {
            return Ok(false);
        }
        (self.area, self.without) = (area, without);
        self.tell()?;
        Ok(true)
    }

    fn tell(&self) -> Result<()> {
        let area = self.area;
        let size = SIZE { cx: (area.right - area.left) / self.less, cy: (area.bottom - area.top) / self.less };
        let (without, count) = (self.without.as_ptr(), self.without.len() as u32);
        // SAFETY: Windows only reads the list and the sizes during the call.
        unsafe { (self.update)(self.thumbnail, std::ptr::null(), 0, without, count, &area, &size, 1).ok()? };
        self.visual.SetSize(windows_numerics::Vector2 { X: size.cx as f32, Y: size.cy as f32 })
    }
}

impl Drop for Others {
    fn drop(&mut self) {
        // SAFETY: it has not been given back before.
        let _ = unsafe { DwmUnregisterThumbnail(self.thumbnail) };
    }
}

unsafe fn numbered(library: HMODULE, number: usize) -> Result<unsafe extern "system" fn() -> isize> {
    // SAFETY: a small number in place of a name is what the function takes for one without a name.
    unsafe { GetProcAddress(library, PCSTR(number as *const u8)) }.ok_or_else(|| Error::from(E_NOTIMPL))
}

/// A window that is open, but shows nothing. Windows shows others only to a window that is left out of such pictures
/// itself. If that was the glass window, no other glass could show it. As long as it is hidden, the pictures are empty.
pub struct Asking(HWND);

impl Asking {
    pub fn new() -> Result<Self> {
        let (class, name) = (w!("Static"), w!("Glass"));
        // A layered window is not drawn before somebody says how.
        let extra = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        // SAFETY: makes a window of a class that Windows brings along. It goes when this is dropped.
        let window = unsafe { CreateWindowExW(extra, class, name, WS_POPUP, 0, 0, 1, 1, None, None, None, None)? };
        let asking = Self(window);
        leave_out(window)?;
        // SAFETY: the window is ours.
        let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
        Ok(asking)
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        // SAFETY: it belongs to this thread, where its glass lives as well.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn leave_out(window: HWND) -> Result<()> {
    #[repr(C)]
    struct Data {
        what: u32,
        value: *mut c_void,
        size: usize,
    }
    const EXCLUDED_FROM_LIVE_PREVIEW: u32 = 13;
    let mut yes = BOOL(1);
    let mut data = Data { what: EXCLUDED_FROM_LIVE_PREVIEW, value: (&raw mut yes).cast(), size: size_of::<BOOL>() };
    // SAFETY: the function has had this form since Windows 7, and only reads what it gets.
    unsafe {
        let set = GetProcAddress(LoadLibraryW(w!("user32.dll"))?, s!("SetWindowCompositionAttribute"))
            .ok_or_else(|| Error::from(E_NOTIMPL))?;
        let set: unsafe extern "system" fn(HWND, *mut Data) -> BOOL = std::mem::transmute(set);
        set(window, &mut data).ok()
    }
}
