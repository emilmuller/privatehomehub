//! What Windows itself uses to show other windows live, but does not document. Found by ADeltaX (blog.adeltax.com).

use std::ffi::c_void;

use windows::{
    UI::Composition::Compositor,
    Win32::{
        Foundation::{HWND, RECT, SIZE},
        Graphics::{
            Direct2D::ID2D1Device,
            DirectComposition::{IDCompositionDesktopDevice, IDCompositionVisual2},
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
};
use windows_core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCSTR, Result, interface, s, w};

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
    unsafe fn CheckEnabled(&self, a: *mut bool, b: *mut bool) -> HRESULT;
}

/// A compositor that also takes visuals of DirectComposition.
pub fn compositor(device: &ID2D1Device) -> Result<(Compositor, IDCompositionDesktopDevice)> {
    let factory = windows_core::factory::<Compositor, IInteropCompositorFactoryPartner>()?;
    let mut made = std::ptr::null_mut();
    unsafe {
        factory.CreateInteropCompositor(device.as_raw(), std::ptr::null_mut(), &Compositor::IID, &mut made).ok()?;
        let compositor = Compositor::from_raw(made);
        let device = compositor.cast()?;
        Ok((compositor, device))
    }
}

type Create = unsafe extern "system" fn(HWND, *mut c_void, *mut *mut c_void, *mut *mut c_void) -> HRESULT;
type Update = unsafe extern "system" fn(
    *mut c_void,
    *const HWND,
    u32,
    *const HWND,
    u32,
    *const RECT,
    *const SIZE,
    u32,
) -> HRESULT;

fn by_number(number: usize) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe { GetProcAddress(LoadLibraryW(w!("dwmapi.dll")).ok()?, PCSTR(number as *const u8)) }
}

/// Lets a window show all the others.
pub fn allow(window: HWND) {
    #[repr(C)]
    struct Data {
        what: u32,
        value: *mut c_void,
        size: usize,
    }
    let mut yes = 1i32;
    let mut data = Data { what: 0xd, value: (&raw mut yes).cast(), size: 4 };
    unsafe {
        let user = LoadLibraryW(w!("user32.dll")).unwrap();
        if let Some(set) = GetProcAddress(user, s!("SetWindowCompositionAttribute")) {
            let set: unsafe extern "system" fn(HWND, *mut Data) -> i32 = std::mem::transmute(set);
            println!("allowed to show other windows: {}", set(window, &mut data));
        }
    }
}

/// Everything on the screen in `from`, without the windows in `without`.
pub fn others(
    window: HWND,
    device: &IDCompositionDesktopDevice,
    from: RECT,
    without: &[HWND],
) -> Result<IDCompositionVisual2> {
    let missing = || windows_core::Error::from(windows::Win32::Foundation::E_NOTIMPL);
    let create: Create = unsafe { std::mem::transmute(by_number(163).ok_or_else(missing)?) };
    let update: Update = unsafe { std::mem::transmute(by_number(164).ok_or_else(missing)?) };
    let (mut visual, mut thumbnail) = (std::ptr::null_mut(), std::ptr::null_mut());
    unsafe {
        let made = create(window, device.as_raw(), &mut visual, &mut thumbnail);
        println!("create others: {made:?}");
        made.ok()?;
        let size = SIZE { cx: from.right - from.left, cy: from.bottom - from.top };
        let set = update(thumbnail, std::ptr::null(), 0, without.as_ptr(), without.len() as u32, &from, &size, 1);
        println!("update others: {set:?}");
        set.ok()?;
        Ok(IDCompositionVisual2::from_raw(visual))
    }
}
