//! How the taskbar of Windows treats our windows: like those of several programs, one for each part of the app. Each has
//! its own icon there, with a number for what is new, a line for how far something is, and a menu of what can be done
//! right away.

use std::{
    env, io,
    path::{Path, PathBuf},
};

use gpui_kit::{App, Hsla, Rgba, SvgRenderer};
use image::RgbaImage;

use crate::{
    ActiveStyle, Icon,
    window_icon::{IconPainter, hex, paint},
};

/// Says which program opens this one, if another one picks the version. See `hub-current`.
const OPENED_BY: &str = "HOMEHUB_OPENED_BY";

/// What the system starts to open the app again: from a pin, a menu or a notification, or with the computer.
pub fn program() -> io::Result<PathBuf> {
    match env::var_os(OPENED_BY).filter(|_| is_opened_by_another()) {
        Some(program) => Ok(program.into()),
        None => env::current_exe(),
    }
}

/// Whether another program picks the version of the app, and opens it again even when this version is gone.
pub fn is_opened_by_another() -> bool {
    env::var_os(OPENED_BY).is_some_and(|program| !program.is_empty())
}

/// Windows that stand together on the taskbar. Pinned there, they start again from there.
pub struct TaskbarGroup<'a> {
    /// Up to 128 letters, without spaces.
    pub id: &'a str,
    pub name: &'a str,
    /// What opens it, with the path of the program.
    pub command: &'a str,
    /// An `.ico` file.
    pub icon: &'a Path,
}

/// Something to do right away, from the menu of a group.
#[derive(Clone, PartialEq)]
pub struct TaskbarTask {
    pub name: String,
    /// What the program takes to do it.
    pub arguments: String,
    /// An `.ico` file.
    pub icon: PathBuf,
}

/// What the taskbar says about a window besides which one it is.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct TaskbarMarks {
    /// How many new things there are.
    pub count: usize,
    pub going: Going,
}

/// How far something is that takes long.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Going {
    #[default]
    Nothing,
    /// Nobody knows how far.
    Somehow,
    /// As a part of 1.
    Share(f32),
}

/// Paints the small round picture with a number in it that lies on an icon. The first one takes long, because it needs the
/// fonts of the computer, so nobody should wait for it.
#[cfg_attr(not(target_os = "windows"), allow(dead_code, reason = "only Windows has such icons"))]
fn number(count: usize, pixels: u32, [ground, ink]: [Hsla; 2], painter: &SvgRenderer) -> Option<RgbaImage> {
    let middle = pixels as f32 / 2.;
    let (words, size) = if count > 9 { ("9+".into(), 0.6) } else { (count.to_string(), 0.74) };
    let size = pixels as f32 * size;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}"><circle cx="{middle}" cy="{middle}" r="{middle}" fill="{}"/><text x="{middle}" y="{}" text-anchor="middle" font-family="Segoe UI, Inter, sans-serif" font-weight="700" font-size="{size}" fill="{}">{words}</text></svg>"#,
        hex(ground),
        middle + size * 0.355,
        hex(ink),
    );
    paint(&svg, pixels, painter)
}

/// The icon of the app for the corner by the clock, as wide and high as it is shown there, with four bytes for each pixel.
/// A dot on it says that something is new.
pub fn clock_icon(is_new: bool, cx: &App) -> Option<(Vec<u8>, u32)> {
    let pixels = clock_icon_size();
    let mut picture = IconPainter::of(cx).picture(Icon::Named("homehub"), pixels)?;
    if is_new {
        dot(&mut picture, cx.style().colors.alert.into());
    }
    Some((picture.into_raw(), pixels))
}

/// Puts a dot in the lower right corner, with a little air around it so that it stands out from what is behind.
fn dot(picture: &mut RgbaImage, color: Rgba) {
    let side = picture.width() as f32;
    let radius = side * 0.25;
    let middle = side - radius;
    let color = [color.r, color.g, color.b].map(|part| part * 255.);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let far = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle);
        let inside = |radius: f32| (radius - far + 0.5).clamp(0., 1.);
        let (dot, cut) = (inside(radius), inside(radius + side / 16.));
        let below = f32::from(pixel[3]) / 255. * (1. - cut);
        let opacity = dot + below * (1. - dot);
        for (part, color) in pixel.0.iter_mut().zip(color) {
            let mixed = color * dot + f32::from(*part) * below * (1. - dot);
            *part = (mixed / opacity.max(f32::EPSILON)).round() as u8;
        }
        pixel[3] = (opacity * 255.).round() as u8;
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) use elsewhere::share_taskbar_group;
#[cfg(not(target_os = "windows"))]
pub use elsewhere::{icon_file_changed, set_taskbar_group, set_taskbar_marks, set_taskbar_tasks};
#[cfg(target_os = "windows")]
pub(crate) use on_windows::share_taskbar_group;
#[cfg(target_os = "windows")]
pub use on_windows::{icon_file_changed, set_taskbar_group, set_taskbar_marks, set_taskbar_tasks};

#[cfg(not(target_os = "windows"))]
use elsewhere::clock_icon_size;
#[cfg(target_os = "windows")]
use on_windows::clock_icon_size;

#[cfg(not(target_os = "windows"))]
mod elsewhere {
    use std::path::Path;

    use gpui_kit::{App, Window};

    use super::{TaskbarGroup, TaskbarMarks, TaskbarTask};

    pub fn set_taskbar_group(_: &TaskbarGroup, _: &Window) {}

    pub(crate) fn share_taskbar_group(_: Option<isize>, _: &Window) {}

    pub fn set_taskbar_tasks(_: Vec<(String, Vec<TaskbarTask>)>) {}

    pub fn icon_file_changed(_: &Path) {}

    pub fn set_taskbar_marks(_: TaskbarMarks, _: &Window, _: &App) {}

    pub fn clock_icon_size() -> u32 {
        32
    }
}

#[cfg(target_os = "windows")]
mod on_windows {
    use std::{
        cell::{OnceCell, RefCell},
        collections::HashMap,
        path::Path,
        thread,
    };

    use gpui_kit::{App, Window};
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            Storage::EnhancedStorage::{
                PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource,
                PKEY_AppUserModel_RelaunchIconResource, PKEY_Title,
            },
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
                StructuredStorage::PROPVARIANT,
            },
            UI::{
                Shell::{
                    Common::{IObjectArray, IObjectCollection},
                    DefSubclassProc, DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
                    ITaskbarList3,
                    PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
                    RemoveWindowSubclass, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify, SetWindowSubclass, ShellLink,
                    TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TaskbarList,
                },
                WindowsAndMessaging::{
                    DestroyIcon, GetSystemMetrics, HICON, RegisterWindowMessageW, SM_CXSMICON, WM_NCDESTROY,
                },
            },
        },
        core::{HSTRING, Interface, PCWSTR, Result, w},
    };

    use super::{Going, TaskbarGroup, TaskbarMarks, TaskbarTask, number};
    use crate::{ActiveStyle, window_icon::native_icon};

    /// Says which of the things that listen to the messages of a window this one is.
    const WATCH: usize = 0x4855_4254;
    /// How large the picture on an icon is without any scaling.
    const NUMBER: f32 = 16.;

    pub fn set_taskbar_group(group: &TaskbarGroup, window: &Window) {
        let Some(handle) = crate::window::native(window) else { return };
        let icon = format!("{},0", group.icon.display());
        let set = || -> Result<()> {
            // SAFETY: the window is open for as long as it is borrowed.
            #[allow(unsafe_code)]
            let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(handle)? };
            // Windows looks at the others when the id changes, so that comes last.
            for (key, value) in [
                (PKEY_AppUserModel_RelaunchCommand, group.command),
                (PKEY_AppUserModel_RelaunchDisplayNameResource, group.name),
                (PKEY_AppUserModel_RelaunchIconResource, &icon),
                (PKEY_AppUserModel_ID, group.id),
            ] {
                // SAFETY: Windows copies both during the call.
                #[allow(unsafe_code)]
                unsafe {
                    store.SetValue(&raw const key, &PROPVARIANT::from(value))?;
                }
            }
            Ok(())
        };
        if let Err(error) = set() {
            tracing::warn!(%error, "a window stays with the others on the taskbar");
        }
    }

    /// Puts a small window in the group of the one that it belongs to, which has this number.
    pub(crate) fn share_taskbar_group(of: Option<isize>, window: &Window) {
        let (Some(of), Some(handle)) = (of, crate::window::native(window)) else { return };
        let share = || -> Result<()> {
            // SAFETY: one of them is open for as long as it is borrowed. The other one was a moment ago, and Windows says
            // so if it is not there any more.
            #[allow(unsafe_code)]
            let (from, to): (IPropertyStore, IPropertyStore) =
                unsafe { (SHGetPropertyStoreForWindow(HWND(of as *mut _))?, SHGetPropertyStoreForWindow(handle)?) };
            // Here, too, the id comes last.
            for key in [
                PKEY_AppUserModel_RelaunchCommand,
                PKEY_AppUserModel_RelaunchDisplayNameResource,
                PKEY_AppUserModel_RelaunchIconResource,
                PKEY_AppUserModel_ID,
            ] {
                // SAFETY: Windows copies what it is given during each call.
                #[allow(unsafe_code)]
                unsafe {
                    to.SetValue(&raw const key, &from.GetValue(&raw const key)?)?;
                }
            }
            Ok(())
        };
        if let Err(error) = share() {
            tracing::warn!(%error, "a window has a button of its own on the taskbar");
        }
    }

    /// Has Windows look at an `.ico` file again. It remembers what was in it, and would go on showing that.
    pub fn icon_file_changed(path: &Path) {
        let path = HSTRING::from(path.as_os_str());
        // SAFETY: with this flag the first thing is a path that ends with a zero, as `HSTRING` does, and Windows copies it
        // during the call.
        #[allow(unsafe_code)]
        unsafe {
            SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(path.as_ptr().cast()), None);
        }
    }

    /// Fills the menus of the groups with these ids. Windows keeps them, also for when the app does not run. It writes files,
    /// which no window should have to wait for.
    pub fn set_taskbar_tasks(menus: Vec<(String, Vec<TaskbarTask>)>) {
        let writes = thread::spawn(move || {
            // SAFETY: the thread belongs to this function, which ends what it begins here.
            #[allow(unsafe_code)]
            let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            for (group, tasks) in menus {
                if let Err(error) = ready.ok().and_then(|()| write_tasks(&group, &tasks)) {
                    tracing::warn!(%error, group, "the taskbar has no menu for a part of the app");
                }
            }
            if ready.is_ok() {
                // SAFETY: as above. Everything that was made is gone by now.
                #[allow(unsafe_code)]
                unsafe {
                    CoUninitialize();
                }
            }
        });
        // Menus that are filled later must not be overtaken by these.
        let _ = writes.join();
    }

    fn write_tasks(group: &str, tasks: &[TaskbarTask]) -> Result<()> {
        let (program, title) = (HSTRING::from(super::program()?.as_os_str()), PKEY_Title);
        // SAFETY: these are plain calls to objects made right here, and they copy all the words they get.
        #[allow(unsafe_code)]
        unsafe {
            let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
            list.SetAppID(&HSTRING::from(group))?;
            let _: IObjectArray = list.BeginList(&mut 0)?;
            if !tasks.is_empty() {
                let all: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
                for task in tasks {
                    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                    link.SetPath(&program)?;
                    link.SetArguments(&HSTRING::from(&task.arguments))?;
                    link.SetIconLocation(&HSTRING::from(task.icon.as_os_str()), 0)?;
                    let store: IPropertyStore = link.cast()?;
                    store.SetValue(&raw const title, &PROPVARIANT::from(task.name.as_str()))?;
                    store.Commit()?;
                    all.AddObject(&link)?;
                }
                list.AddUserTasks(&all)?;
            }
            list.CommitList()
        }
    }

    /// An icon that goes away with this.
    struct Owned(HICON);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: nobody else has it, because the taskbar shows a copy.
            #[allow(unsafe_code)]
            let gone = unsafe { DestroyIcon(self.0) };
            if let Err(error) = gone {
                tracing::debug!(%error, "an icon stays in memory");
            }
        }
    }

    struct Marked {
        marks: TaskbarMarks,
        number: Option<Owned>,
    }

    thread_local! {
        /// Windows only lets the thread of the windows do this.
        static BAR: OnceCell<Option<ITaskbarList3>> = const { OnceCell::new() };
        static MARKED: RefCell<HashMap<isize, Marked>> = RefCell::default();
    }

    /// Says what is new in a window, and how far something is there.
    pub fn set_taskbar_marks(marks: TaskbarMarks, window: &Window, cx: &App) {
        let Some(handle) = crate::window::native(window) else { return };
        let key = handle.0 as isize;
        let before = MARKED.with_borrow(|all| all.get(&key).map(|marked| marked.marks));
        if before.unwrap_or_default() == marks {
            return;
        }
        let is_known = before.is_some();
        let old = MARKED.with_borrow_mut(|all| {
            let marked = all.entry(key).or_insert(Marked { marks, number: None });
            marked.marks = marks;
            marked.number.take_if(|_| marks.count == 0)
        });
        if !is_known {
            // SAFETY: `watch` has the form that Windows wants, and stops listening when the window goes away.
            #[allow(unsafe_code)]
            let listens = unsafe { SetWindowSubclass(handle, Some(watch), WATCH, 0) };
            if !listens.as_bool() {
                tracing::warn!("a window that opens again on the taskbar has no marks");
            }
        }
        put(handle);
        drop(old);
        if marks.count > 0 && before.unwrap_or_default().count != marks.count {
            bring_number(key, marks.count, window, cx);
        }
    }

    /// Paints the number of a window in the background. Until it is there, the one before it stays.
    fn bring_number(key: isize, count: usize, window: &Window, cx: &App) {
        let pixels = (NUMBER * window.scale_factor()).round() as u32;
        let (style, painter) = (cx.style(), cx.svg_renderer());
        let colors = [style.colors.alert, gpui_kit::white()];
        let painting = cx.background_executor().spawn(async move { number(count, pixels, colors, &painter) });
        cx.spawn(async move |_| {
            let Some(number) = painting.await.and_then(|picture| native_icon(&picture)).map(Owned) else { return };
            let old = MARKED.with_borrow_mut(|all| {
                // Gone if the window was closed, or if there is something else to say by now.
                let marked = all.get_mut(&key).filter(|marked| marked.marks.count == count)?;
                Some(marked.number.replace(number))
            });
            if old.is_some() {
                put(HWND(key as *mut _));
            }
        })
        .detach();
    }

    /// Shows the marks of a window. It has to have a button on the taskbar for that, or nothing happens.
    fn put(window: HWND) {
        let marks = MARKED.with_borrow(|all| {
            let marked = all.get(&(window.0 as isize))?;
            Some((marked.marks, marked.number.as_ref().map(|number| number.0)))
        });
        let Some((marks, number)) = marks else { return };
        let bar = BAR.with(|bar| bar.get_or_init(connect).clone());
        let Some(bar) = bar else { return };
        let words = match marks.count {
            0 => HSTRING::new(),
            count => HSTRING::from(format!("{count} new")),
        };
        let set = || -> Result<()> {
            // SAFETY: the window belongs to this thread, and the icon stays in `MARKED` until after the call.
            #[allow(unsafe_code)]
            unsafe {
                bar.SetOverlayIcon(window, number.unwrap_or_default(), PCWSTR(words.as_ptr()))?;
                match marks.going {
                    Going::Nothing => bar.SetProgressState(window, TBPF_NOPROGRESS),
                    Going::Somehow => bar.SetProgressState(window, TBPF_INDETERMINATE),
                    Going::Share(share) => {
                        bar.SetProgressState(window, TBPF_NORMAL)?;
                        // Something small is there from the start, so that people see that it began.
                        bar.SetProgressValue(window, (share.clamp(0.02, 1.) * 1000.) as u64, 1000)
                    }
                }
            }
        };
        if let Err(error) = set() {
            tracing::debug!(%error, "a window has no marks on the taskbar yet");
        }
    }

    fn connect() -> Option<ITaskbarList3> {
        // SAFETY: the thread of the windows is ready for this since the first one opened.
        #[allow(unsafe_code)]
        let bar = unsafe {
            CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                .and_then(|bar| bar.HrInit().map(|()| bar))
        };
        bar.inspect_err(|error| tracing::warn!(%error, "the taskbar cannot show marks")).ok()
    }

    /// Windows says with this message that a window has got a button, which is some time after it opened, and again when
    /// the taskbar itself starts anew.
    fn has_button() -> u32 {
        thread_local!(static MESSAGE: u32 = {
            // SAFETY: the name lives as long as the program.
            #[allow(unsafe_code)]
            unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) }
        });
        MESSAGE.with(|message| *message)
    }

    /// Called by Windows for every message to a window that has marks.
    #[allow(unsafe_code)]
    unsafe extern "system" fn watch(window: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if message == WM_NCDESTROY {
            // SAFETY: Windows calls this with a window that is there, on the thread it belongs to.
            let _ = unsafe { RemoveWindowSubclass(window, Some(watch), WATCH) };
            MARKED.with_borrow_mut(|all| all.remove(&(window.0 as isize)));
        } else if message == has_button() {
            put(window);
        }
        // SAFETY: everything goes on just as it came.
        unsafe { DefSubclassProc(window, message, w, l) }
    }

    pub fn clock_icon_size() -> u32 {
        // SAFETY: it only takes a number.
        #[allow(unsafe_code)]
        let pixels = unsafe { GetSystemMetrics(SM_CXSMICON) };
        u32::try_from(pixels).ok().filter(|pixels| *pixels > 0).unwrap_or(16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dot_stands_apart_from_the_icon() {
        let mut picture = RgbaImage::from_pixel(32, 32, image::Rgba([0, 0, 255, 255]));
        dot(&mut picture, Rgba { r: 1., g: 0., b: 0., a: 1. });
        assert_eq!(picture.get_pixel(24, 24).0, [255, 0, 0, 255]);
        assert_eq!(picture.get_pixel(4, 4).0, [0, 0, 255, 255]);
        // Between the two, one can look through.
        assert_eq!(picture.get_pixel(15, 23)[3], 0);
    }
}
