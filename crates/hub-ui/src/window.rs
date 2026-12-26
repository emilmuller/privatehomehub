use std::{collections::HashSet, rc::Rc, sync::OnceLock};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Div, FontWeight, Global, Hsla, MouseButton, Pixels, PlatformDisplay, Role, SharedString,
    Size, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations,
    WindowId, WindowOptions, div, point, px, rgb,
};

use crate::{ActiveStyle, Icon, Platform, Style, StyledText, frame::is_at_top};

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
    #[cfg(target_os = "macos")]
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

#[cfg(target_os = "windows")]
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
            traffic_light_position: Some(point(px(14.), px(15.))),
        }),
        app_owns_titlebar_drag: true,
        app_id: Some(app_id.to_owned()),
        // On Windows 11 the material of the system takes its place, see `system`.
        window_background: if cfg!(any(target_os = "windows", target_os = "macos")) {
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

/// The strip at the top that moves the window. Windows and Linux get their window buttons here, macOS brings its own.
#[derive(IntoElement, Default)]
pub struct TitleBar {
    children: Vec<AnyElement>,
    in_the_dark: bool,
}

impl TitleBar {
    pub fn new() -> Self {
        Self::default()
    }

    /// For the top of something that is always dark, such as a photo that fills the window.
    pub fn in_the_dark(mut self) -> Self {
        self.in_the_dark = true;
        self
    }
}

impl ParentElement for TitleBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut style = Style::clone(&cx.style());
        let at_top = is_at_top(window, cx);
        if self.in_the_dark {
            style.colors = style.colors.on_photo();
        }
        div()
            .id("title-bar")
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
                    .pl(if at_top && style.platform == Platform::MacOs { px(84.) } else { px(20.) })
                    .window_control_area(WindowControlArea::Drag)
                    // Windows moves the window by itself. The others want to be asked.
                    .when(!cfg!(target_os = "windows"), |this| {
                        this.on_mouse_down(MouseButton::Left, |event, window, _| {
                            if event.click_count == 2 {
                                window.titlebar_double_click();
                            } else {
                                window.start_window_move();
                            }
                        })
                    })
                    .text_caption(&style)
                    .when(!window.is_window_active(), |this| this.text_color(style.colors.text_tertiary))
                    .children(self.children),
            )
            .when(at_top && style.platform != Platform::MacOs, |this| this.child(window_buttons(&style, window)))
    }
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

    fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize | Self::Restore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    fn act(self, window: &mut Window) {
        match self {
            Self::Minimize => window.minimize_window(),
            Self::Maximize | Self::Restore => window.zoom_window(),
            Self::Close => window.remove_window(),
        }
    }
}

/// What closes, hides and resizes a window. A Mac brings its own.
pub fn window_buttons(style: &Style, window: &Window) -> impl IntoElement + use<> {
    let middle = if window.is_maximized() { Control::Restore } else { Control::Maximize };
    let mark = mark(style).map(|mark| mark.mx(px(8.)).py(px(2.)));
    div().flex().flex_none().h_full().items_center().children(mark).child(controls(
        &[Control::Minimize, middle, Control::Close],
        style,
        window,
    ))
}

/// The only button that a dialog has.
pub(crate) fn close_button(style: &Style, window: &Window) -> impl IntoElement + use<> {
    controls(&[Control::Close], style, window)
}

fn controls(controls: &[Control], style: &Style, window: &Window) -> impl IntoElement + use<> {
    let fluent = style.platform == Platform::Windows;
    let active = window.is_window_active();
    // Above the area that moves the window, which would answer for them otherwise.
    div()
        .relative()
        .occlude()
        .flex()
        .flex_none()
        .h_full()
        .when(!fluent, |this| this.items_center().gap(px(10.)).pr(px(12.)))
        .children(
            controls
                .iter()
                .map(|&control| {
                    let button = div()
                        .id(control.name())
                        .role(Role::Button)
                        .aria_label(control.name())
                        .flex()
                        .items_center()
                        .justify_center()
                        .window_control_area(control.area())
                        // On Windows the system acts on the area above, and shows its snap layouts for it.
                        .when(!cfg!(target_os = "windows"), |this| {
                            this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, window, _| control.act(window))
                        });
                    let color = if active { style.colors.text } else { style.colors.text_tertiary };
                    if fluent {
                        fluent_button(button, control, color, style)
                    } else {
                        round_button(button, control, color, style)
                    }
                })
                .collect::<Vec<_>>(),
        )
}

/// As tall as the title bar, right up in the corner, and a close button that turns red.
fn fluent_button(
    button: gpui_kit::Stateful<Div>,
    control: Control,
    color: Hsla,
    style: &Style,
) -> gpui_kit::Stateful<Div> {
    let glyph = match control {
        Control::Minimize => "\u{e921}",
        Control::Maximize => "\u{e922}",
        Control::Restore => "\u{e923}",
        Control::Close => "\u{e8bb}",
    };
    let (hover, pressed) = if control == Control::Close {
        (rgb(0xc42b1c).into(), Hsla { a: 0.9, ..rgb(0xc42b1c).into() })
    } else {
        (style.colors.subtle_hover, style.colors.subtle_pressed)
    };
    button
        .w(px(46.))
        .h_full()
        .text_color(color)
        .hover(|this| {
            let this = this.bg(hover);
            if control == Control::Close { this.text_color(gpui_kit::white()) } else { this }
        })
        .active(|this| this.bg(pressed))
        .map(|this| match &style.window_font {
            Some(font) => {
                this.font_family(font.clone()).text_size(px(10.)).font_weight(FontWeight::NORMAL).child(glyph)
            }
            None => this.child(glyph_of(control, px(12.), color)),
        })
}

fn round_button(
    button: gpui_kit::Stateful<Div>,
    control: Control,
    color: Hsla,
    style: &Style,
) -> gpui_kit::Stateful<Div> {
    button
        .size(px(24.))
        .rounded_full()
        .bg(style.colors.control)
        .hover(|this| this.bg(style.colors.control_hover))
        .active(|this| this.bg(style.colors.control_pressed))
        .child(glyph_of(control, px(14.), color))
}

fn glyph_of(control: Control, size: Pixels, color: Hsla) -> impl IntoElement {
    let name = match control {
        Control::Minimize => "minus",
        Control::Maximize => "maximize",
        Control::Restore => "window-restore",
        Control::Close => "close",
    };
    Icon::Named(name).size(size).plain().text_color(color)
}
