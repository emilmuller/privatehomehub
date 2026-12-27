use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::OnceLock,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Decorations, Div, FontWeight, Global, Hsla, MouseButton, Pixels, PlatformDisplay, Point,
    Role, SharedString, Size, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowDecorations, WindowId, WindowKind, WindowOptions, div, point, px, rgb, white,
};

use crate::{ActiveStyle, Icon, Platform, Style, StyledText, frame::tab_row, tools::text_width};

/// Takes away the shadow that Windows puts around the whole of a window, also where nothing is drawn. For small ones that
/// float on the screen and draw a shadow of their own.
pub fn remove_system_shadow(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute};

        let Some(handle) = native(window) else { return };
        let policy = DWMNCRP_DISABLED;
        // SAFETY: the window is open for as long as it is borrowed, and Windows only reads the policy during the call.
        #[allow(unsafe_code)]
        let done = unsafe {
            DwmSetWindowAttribute(
                handle,
                DWMWA_NCRENDERING_POLICY,
                (&raw const policy).cast(),
                size_of_val(&policy) as u32,
            )
        };
        if let Err(error) = done {
            tracing::warn!(%error, "a window keeps the shadow of the system");
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

/// Lets clicks outside of `bounds` go to whatever is below the window, for one that is larger than what is drawn in it.
pub fn take_clicks_in(bounds: Bounds<Pixels>, window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};

        let Some(handle) = native(window) else { return };
        let scale = window.scale_factor();
        let [left, top] = [bounds.left(), bounds.top()].map(|edge| (f32::from(edge) * scale).floor() as i32);
        let [right, bottom] = [bounds.right(), bounds.bottom()].map(|edge| (f32::from(edge) * scale).ceil() as i32);
        // SAFETY: the window is open for as long as it is borrowed, and from here on the region belongs to Windows.
        #[allow(unsafe_code)]
        let done = unsafe { SetWindowRgn(handle, Some(CreateRectRgn(left, top, right, bottom)), false) };
        if done == 0 {
            tracing::warn!("a window takes the clicks around it");
        }
    }
    #[cfg(target_os = "linux")]
    if let Err(error) = shape_on_x11(bounds, window) {
        tracing::warn!(%error, "a window takes the clicks around it");
    }
    // Clicks on a Mac go through whatever is empty in any case.
    #[cfg(any(target_os = "macos", target_family = "wasm"))]
    let _ = (bounds, window);
}

/// gpui only does this with Wayland.
#[cfg(target_os = "linux")]
fn shape_on_x11(bounds: Bounds<Pixels>, window: &Window) -> Result<(), Box<dyn std::error::Error>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::{
            shape::{ConnectionExt, SK, SO},
            xproto::{ClipOrdering, Rectangle},
        },
        rust_connection::RustConnection,
    };

    thread_local! {
        static SCREEN: std::cell::OnceCell<RustConnection> = const { std::cell::OnceCell::new() };
    }

    let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window)?.as_raw() else { return Ok(()) };
    let scale = window.scale_factor();
    let pixels = |length: Pixels| f32::from(length) * scale;
    let takes = Rectangle {
        x: pixels(bounds.left()).floor() as i16,
        y: pixels(bounds.top()).floor() as i16,
        width: pixels(bounds.size.width).ceil() as u16,
        height: pixels(bounds.size.height).ceil() as u16,
    };
    SCREEN.with(|screen| {
        if screen.get().is_none() {
            let _ = screen.set(x11rb::connect(None)?.0);
        }
        let Some(screen) = screen.get() else { return Ok(()) };
        let window = handle.window.get();
        screen.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, window, 0, 0, &[takes])?;
        screen.flush()?;
        Ok(())
    })
}

/// Leaves the keys with the program that somebody uses, also when they click something in this window.
pub fn never_take_keys(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE,
        };
        let Some(handle) = native(window) else { return };
        // SAFETY: the window is open for as long as it is borrowed, and one bit of its style changes.
        #[allow(unsafe_code)]
        unsafe {
            let style = GetWindowLongPtrW(handle, GWL_EXSTYLE);
            SetWindowLongPtrW(handle, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

/// Leaves a window out of screenshots and of what others see of a shared screen, whichever program takes them.
pub fn hide_from_captures(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
        let Some(handle) = native(window) else { return };
        // SAFETY: the window is open for as long as it is borrowed.
        #[allow(unsafe_code)]
        let done = unsafe { SetWindowDisplayAffinity(handle, WDA_EXCLUDEFROMCAPTURE) };
        if let Err(error) = done {
            tracing::warn!(%error, "others may see a window that is only for whoever sits here");
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

/// How long nobody has touched the mouse or the keyboard, in any program. Nothing where the system does not say.
pub fn unused_for() -> Option<Duration> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            System::SystemInformation::GetTickCount,
            UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        };
        let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: it gets a place for the answer that says how large it is.
        #[allow(unsafe_code)]
        let now = unsafe { GetLastInputInfo(&mut last).as_bool().then(|| GetTickCount()) }?;
        // Both start over after 49 days.
        Some(Duration::from_millis(now.wrapping_sub(last.dwTime).into()))
    }
    #[cfg(not(target_os = "windows"))]
    None
}

/// Whether something fills the screen that nothing should come in front of, such as a film, a game or a presentation, or
/// nobody can see it because it is locked.
pub fn is_screen_taken() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::{
            QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
            SHQueryUserNotificationState,
        };
        // SAFETY: only asks.
        #[allow(unsafe_code)]
        let state = unsafe { SHQueryUserNotificationState() };
        let taken = [QUNS_NOT_PRESENT, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE];
        state.is_ok_and(|state| taken.contains(&state))
    }
    #[cfg(not(target_os = "windows"))]
    false
}

/// Whether [`keep_on_top`] does something on this system.
pub const CAN_STAY_ON_TOP: bool = cfg!(target_os = "windows");

/// Keeps a window above all others, or lets it go again.
pub fn keep_on_top(on_top: bool, window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        let Some(handle) = native(window) else { return };
        let place = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: the window is open for as long as it is borrowed, and nothing but its order changes.
        #[allow(unsafe_code)]
        let done = unsafe { SetWindowPos(handle, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        if let Err(error) = done {
            tracing::warn!(%error, "a window does not stay on top");
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (on_top, window);
}

/// Gives a window another size, and leaves it where it is among the others. `Window::resize` brings it to the front on
/// Windows, and so takes the keyboard from what somebody has just opened.
pub fn set_size(size: Size<Pixels>, window: &mut Window, cx: &App) {
    set_size_and_rise(size, px(0.), window, cx);
}

/// Whether the app can say where a window goes that is there already.
pub(crate) const CAN_RISE: bool = cfg!(target_os = "windows");

/// The same, and moves it up by so much, where the system lets it. See [`CAN_RISE`].
pub(crate) fn set_size_and_rise(size: Size<Pixels>, up: Pixels, window: &mut Window, cx: &App) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Foundation::RECT,
            UI::WindowsAndMessaging::{
                GetClientRect, GetWindowRect, SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
                SWP_NOZORDER, SetWindowPos,
            },
        };
        let Some(handle) = native(window) else { return };
        let inside = size.to_device_pixels(window.scale_factor());
        let up = (f32::from(up) * window.scale_factor()).ceil() as i32;
        // It tells the app about its new size at once, which is busy with this window until then.
        cx.spawn(async move |_| {
            let (mut around, mut within) = (RECT::default(), RECT::default());
            // SAFETY: it reads and changes only the size and the place of a window. If that has closed by now, Windows says so.
            #[allow(unsafe_code)]
            let done = unsafe {
                GetWindowRect(handle, &mut around).and_then(|()| GetClientRect(handle, &mut within)).and_then(|()| {
                    let width = inside.width.0 + (around.right - around.left) - (within.right - within.left);
                    let height = inside.height.0 + (around.bottom - around.top) - (within.bottom - within.top);
                    let stays = if up > 0 { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOMOVE };
                    let keep = stays | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE;
                    SetWindowPos(handle, None, around.left, around.top - up, width, height, keep)
                })
            };
            if let Err(error) = done {
                tracing::debug!(%error, "a window keeps its size");
            }
        })
        .detach();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (up, cx);
        window.resize(size);
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn native(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// The number that Windows has for a window, or `None` on other systems.
pub fn number_of(window: &Window) -> Option<isize> {
    #[cfg(target_os = "windows")]
    return native(window).map(|handle| handle.0 as isize);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        None
    }
}

/// Windows that float on the screen without a frame.
#[derive(Default)]
struct Floating(HashSet<WindowId>);

impl Global for Floating {}

pub(crate) fn floats(window: &Window, cx: &App) -> bool {
    cx.try_global::<Floating>().is_some_and(|floating| floating.0.contains(&window.window_handle().window_id()))
}

/// Lets the screen be seen where a window draws nothing, for something that floats on it. Call it before anything else.
pub fn see_through(window: &mut Window, cx: &mut App) {
    cx.default_global::<Floating>().0.insert(window.window_handle().window_id());
    paint_root(false, window, cx);
}

/// The root of every window with controls in it paints a background, unless it is told not to.
pub(crate) fn paint_root(paints: bool, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        if let Some(Some(root)) = window.root::<gpui_kit::base::Root>() {
            root.update(cx, |root, cx| {
                root.style().background = (!paints).then(|| gpui_kit::transparent_black().into());
                cx.notify();
            });
        }
    });
}

/// Lets a program that runs already bring its window to the front, which Windows allows only to the one in use.
pub fn let_others_come_to_front() {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        // SAFETY: it takes a number and touches no memory of ours.
        #[allow(unsafe_code)]
        let done = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        if let Err(error) = done {
            tracing::warn!(%error, "the running app may stay in the background");
        }
    }
}

/// Brings a window back to the front when somebody is done with what the app sent them to another program for, such as a
/// sign-in in the browser. Only for that: nobody wants a window to jump in front of what they are doing.
pub fn come_back_to_front(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
        // Windows lets a program to the front if the last input came from it. This one moves and presses nothing.
        let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
        // SAFETY: it reads one value, which lives until it returns.
        #[allow(unsafe_code)]
        unsafe {
            SendInput(&[nothing], size_of::<INPUT>() as i32);
        }
    }
    window.activate_window();
}

/// What every window says next to its buttons, and first in its title, if this is not the app that somebody lives with.
static MARK: OnceLock<SharedString> = OnceLock::new();

/// Marks every window of this app, so that nobody takes a copy that tries something out for their own. Call it before
/// the first one opens.
pub fn mark_windows(mark: SharedString) {
    let _ = MARK.set(mark);
}

/// The words of [`mark_windows`], if there are any.
pub(crate) fn mark(style: &Style) -> Option<Div> {
    MARK.get().map(|mark| {
        div()
            .px(px(8.))
            .rounded_full()
            .bg(style.colors.waiting)
            .text_caption(style)
            .text_color(style.colors.on_waiting)
            .whitespace_nowrap()
            .child(mark.clone())
    })
}

/// Gives a window the name under which the system lists it.
pub fn set_title(title: &str, window: &mut Window) {
    window.set_window_title(&marked(title));
}

fn marked(title: &str) -> SharedString {
    MARK.get().map_or_else(|| title.to_owned().into(), |mark| format!("{mark}: {title}").into())
}

/// The screen that somebody works on: the one with the window in front, whichever program that belongs to.
pub fn screen_in_use(cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
    #[cfg(target_os = "windows")]
    {
        use gpui_kit::DisplayId;
        use windows::Win32::{
            Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow},
            UI::WindowsAndMessaging::GetForegroundWindow,
        };
        // SAFETY: both only ask Windows, which answers with the main screen if there is no window in front.
        #[allow(unsafe_code)]
        let screen = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) };
        if let Some(display) = cx.find_display(DisplayId::new(screen.0 as u64)) {
            return Some(display);
        }
    }
    cx.primary_display()
}

/// How every window of the app opens: with room for our own title bar.
pub fn app_window_options(
    title: SharedString,
    app_id: &str,
    bounds: WindowBounds,
    least: Size<Pixels>,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(least),
        titlebar: Some(TitlebarOptions {
            title: Some(marked(&title)),
            appears_transparent: true,
            traffic_light_position: Some(point(px(19.), px(19.))),
        }),
        app_owns_titlebar_drag: true,
        app_id: Some(app_id.to_owned()),
        // Windows and macOS put glass behind it, see `window_glass.rs`. In a browser there is nothing behind it.
        window_background: if cfg!(any(target_os = "windows", target_os = "macos", target_family = "wasm")) {
            WindowBackgroundAppearance::Opaque
        } else {
            WindowBackgroundAppearance::Transparent
        },
        window_decorations: Some(WindowDecorations::Client),
        ..window_options()
    }
}

/// What all windows have in common. Without this, gpui shows no more than 30 pictures a second in a window that is not
/// in use, and people see that beside the one that is.
pub fn window_options() -> WindowOptions {
    WindowOptions { inactive_frame_interval: None, ..Default::default() }
}

/// For a window that floats above the others and has no frame, so that people see only what is drawn in it. It does not
/// take the keys from the window that has them.
pub fn floating_options(bounds: Bounds<Pixels>, display: Option<Rc<dyn PlatformDisplay>>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display.map(|display| display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        ..window_options()
    }
}

/// The strip at the top that moves the window. Windows and Linux get their window buttons here, macOS brings its own.
#[derive(IntoElement, Default)]
pub struct TitleBar {
    children: Vec<AnyElement>,
}

impl TitleBar {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ParentElement for TitleBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let (buttons, tabs) = (window_buttons(window, cx), tab_row(window, cx));
        let bar = div()
            .id("title-bar")
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .h(style.metrics.title_bar_height)
            .child(
                div()
                    .id("title-bar-drag")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .pl(left_of_window(cx).max(px(16.)))
                    .moves_window()
                    .text_caption(&style)
                    .when(!window.is_window_active(), |this| this.text_color(style.colors.text_tertiary))
                    .children(self.children),
            )
            // They have to be read on what is dark as well.
            .children(buttons);
        div().flex().flex_col().flex_none().w_full().child(bar).children(tabs)
    }
}

thread_local! {
    /// The window that somebody holds where it can be moved, until they move it.
    static HELD: Cell<Option<WindowId>> = const { Cell::new(None) };
}

/// For what moves a window. A click there with the right button opens the menu that the system has for every window, with
/// Move, Size and Close.
pub trait WindowMenuArea: InteractiveElement + Sized {
    /// Somebody can move the window by this, except where something on it does something with the press.
    fn moves_window(self) -> Self {
        let this = self.window_control_area(WindowControlArea::Drag).offers_window_menu();
        if cfg!(target_os = "windows") {
            // It moves the window by itself. The others want to be asked.
            return this;
        }
        this.on_background_mouse_down(|event, window, _| {
            if event.click_count == 2 {
                match cfg!(target_os = "macos") {
                    // What it does there is a setting of the system.
                    true => window.titlebar_double_click(),
                    false if window.is_resizable() => window.zoom_window(),
                    false => {}
                }
            } else {
                HELD.set(Some(window.window_handle().window_id()));
            }
        })
        // Not with the press already: after a quick click the system would never hear that the button was let go, and the
        // window would hang on the mouse, and the keyboard with it.
        .on_mouse_move(|event, window, _| {
            let is_held = HELD.get() == Some(window.window_handle().window_id());
            if is_held {
                HELD.set(None);
                if event.pressed_button == Some(MouseButton::Left) {
                    window.start_window_move();
                }
            }
        })
        .on_mouse_up(MouseButton::Left, |_, _, _| HELD.set(None))
    }

    fn offers_window_menu(self) -> Self {
        self.on_mouse_up(MouseButton::Right, |event, window, cx| {
            // Something that lies on it has a menu of its own, or none.
            if matches!(window.window_control_at_pointer(), Some(WindowControlArea::Drag)) {
                cx.stop_propagation();
                open_system_menu(event.position, window);
            }
        })
    }
}

impl<E: InteractiveElement> WindowMenuArea for E {}

/// Windows opens it by itself with Alt and the space bar, but not for a click on a title bar that a program draws.
fn open_system_menu(position: Point<Pixels>, window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Foundation::{LPARAM, POINT, WPARAM},
            UI::WindowsAndMessaging::{GetCursorPos, PostMessageW},
        };
        /// The taskbar asks a window for its menu with this. It has no name in the headers of Windows.
        const WM_POPUPSYSTEMMENU: u32 = 0x313;
        let _ = position;
        let Some(handle) = native(window) else { return };
        let mut at = POINT::default();
        // SAFETY: Only asks where the pointer is.
        #[allow(unsafe_code)]
        let known = unsafe { GetCursorPos(&mut at) };
        if known.is_ok() {
            let place = ((at.y as u16 as u32) << 16 | at.x as u16 as u32) as isize;
            // SAFETY: The window is there while it handles a click, and nothing is handed over.
            #[allow(unsafe_code)]
            let _ = unsafe { PostMessageW(Some(handle), WM_POPUPSYSTEMMENU, WPARAM(0), LPARAM(place)) };
        }
    }
    #[cfg(not(target_os = "windows"))]
    window.show_window_menu(position);
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Control {
    fn name(self) -> &'static str {
        match self {
            Self::Minimize => "Minimize",
            Self::Maximize => "Maximize",
            Self::Restore => "Restore",
            Self::Close => "Close",
        }
    }

    /// What it is in the font that Windows has for this.
    fn letter(self) -> &'static str {
        match self {
            Self::Minimize => "\u{e921}",
            Self::Maximize => "\u{e922}",
            Self::Restore => "\u{e923}",
            Self::Close => "\u{e8bb}",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Minimize => "minus",
            Self::Maximize => "maximize",
            Self::Restore => "window-restore",
            Self::Close => "close",
        }
    }

    fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize | Self::Restore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    /// Whether Windows has to know where it is, to show its snap layouts, and then also acts on a click. It isn't told about
    /// the others, because it would show a yellow label from the time of Windows 95 over them.
    fn has_snap_layouts(self) -> bool {
        matches!(self, Self::Maximize | Self::Restore)
    }

    fn act(self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Minimize => window.minimize_window(),
            Self::Maximize | Self::Restore => window.zoom_window(),
            Self::Close => close(window, cx),
        }
    }
}

type BeforeClosing = fn(&mut Window, &mut App) -> bool;

/// What to ask before a window closes, see [`before_closing`].
#[derive(Default)]
struct Asked(HashMap<WindowId, BeforeClosing>);

impl Global for Asked {}

/// Calls this whenever somebody closes this window, with our button or with what their system has for it. It stays open if
/// that says no.
pub fn before_closing(window: &mut Window, cx: &mut App, can_close: BeforeClosing) {
    cx.default_global::<Asked>().0.insert(window.window_handle().window_id(), can_close);
    window.on_window_should_close(cx, can_close);
}

pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Asked>().0.remove(&window);
}

/// Closes a window as its system does, so that it hears of it before, as a call does that hangs up.
fn close(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE},
        };
        if let Some(handle) = native(window) {
            // SAFETY: The window is there while it handles a click, and nothing is handed over.
            #[allow(unsafe_code)]
            let asked = unsafe { PostMessageW(Some(handle), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            if asked.is_ok() {
                return;
            }
        }
    }
    let asked = cx.try_global::<Asked>().and_then(|asked| asked.0.get(&window.window_handle().window_id())).copied();
    if asked.is_none_or(|can_close| can_close(window, cx)) {
        window.remove_window();
    }
}

/// What the buttons of a window take in its upper left corner, before anything else begins. Only a Mac has them there.
pub fn left_of_window(cx: &App) -> Pixels {
    if cx.style().platform == Platform::MacOs { px(92.) } else { px(0.) }
}

/// What closes, hides and resizes a window, for the upper right corner. Put it last into the row at the top of the window.
/// A Mac brings its own, at the left.
pub fn window_buttons(window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    let middle = if window.is_maximized() { Control::Restore } else { Control::Maximize };
    controls(&[Control::Minimize, middle, Control::Close], window, cx)
}

/// How much room these take.
pub(crate) fn width_of_buttons(window: &Window, cx: &App) -> Pixels {
    let count = offered(&[Control::Minimize, Control::Maximize, Control::Close], window, cx).count();
    let mark = MARK.get().map(|mark| {
        let style = cx.style();
        text_width(mark, style.metrics.caption.size, FontWeight::NORMAL, &style, window) + px(32.)
    });
    CONTROL * count as f32 + mark.filter(|_| count > 0).unwrap_or_default()
}

/// The same for a window that always has the same size.
pub fn buttons_without_maximize(window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    controls(&[Control::Minimize, Control::Close], window, cx)
}

/// The only button that a dialog has.
pub(crate) fn close_button(window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    controls(&[Control::Close], window, cx)
}

/// How wide each of them is.
const CONTROL: Pixels = px(46.);

/// Those of them that a window has here.
fn offered<'a>(controls: &'a [Control], window: &Window, cx: &App) -> impl Iterator<Item = &'a Control> + use<'a> {
    let offers = window.window_controls();
    // A tab in a browser has none of these, but the windows in it do. On a phone, those fill the page.
    let is_tab = cfg!(target_family = "wasm") && !offers.maximize && !window.is_maximized();
    // Some desktops of Linux put a bar with the same buttons above every window.
    let has_bar = cfg!(target_os = "linux") && matches!(window.window_decorations(), Decorations::Server);
    let has_any = cx.style().platform != Platform::MacOs && !is_tab && !has_bar;
    controls.iter().filter(move |control| {
        has_any
            && match control {
                Control::Minimize => offers.minimize,
                Control::Maximize | Control::Restore => offers.maximize,
                Control::Close => true,
            }
    })
}

/// As Windows draws them, and as high as the row that they are in.
fn controls(controls: &[Control], window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    let style = cx.style();
    let mut controls = offered(controls, window, cx).peekable();
    controls.peek()?;
    let c = &style.colors;
    let color = if window.is_window_active() { c.text } else { c.text_tertiary };
    let buttons = controls.map(|&control| {
        let (hover, pressed, over) = match control {
            Control::Close => (rgb(0xc42b1c).into(), Hsla { a: 0.9, ..rgb(0xc42b1c).into() }, white()),
            _ => (c.subtle_hover, c.subtle_pressed, color),
        };
        div()
            .id(control.name())
            .role(Role::Button)
            .aria_label(control.name())
            .flex()
            .items_center()
            .justify_center()
            .w(CONTROL)
            .h_full()
            .text_color(color)
            .hover(|this| this.bg(hover).text_color(over))
            .active(|this| this.bg(pressed))
            .when(!cfg!(target_os = "windows") || control.has_snap_layouts(), |this| {
                this.window_control_area(control.area())
            })
            .when(!cfg!(target_os = "windows") || !control.has_snap_layouts(), |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| control.act(window, cx))
            })
            .map(|this| match &style.window_font {
                Some(font) => this
                    .font_family(font.clone())
                    .text_size(px(10.))
                    .font_weight(FontWeight::NORMAL)
                    .child(control.letter()),
                None => this.child(Icon::Named(control.icon()).size(px(12.)).plain()),
            })
    });
    let buttons: Vec<_> = buttons.collect();
    let mark = mark(&style).map(|mark| mark.mx(px(8.)));
    // Above the area that moves the window, which would answer for them otherwise.
    Some(div().relative().occlude().flex().flex_none().items_center().h_full().children(mark).children(buttons))
}
