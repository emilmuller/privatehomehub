use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, FontWeight, Hsla, MouseButton, Pixels, Role, SharedString, Size, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions, div, point, px, rgb,
    size,
};

use crate::{ActiveStyle, Platform, Style, StyledText};

/// Takes away the shadow that Windows puts around the whole of a window, also where nothing is drawn. For small ones that
/// float on the screen and draw a shadow of their own.
pub fn remove_system_shadow(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::{
            Foundation::HWND,
            Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute},
        };

        let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
        let Ok(RawWindowHandle::Win32(handle)) = handle else { return };
        let policy = DWMNCRP_DISABLED;
        // SAFETY: the window is open for as long as it is borrowed, and Windows only reads the policy during the call.
        #[allow(unsafe_code)]
        let done = unsafe {
            DwmSetWindowAttribute(
                HWND(handle.hwnd.get() as *mut _),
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

/// How every window of the app opens: with room for our own title bar.
pub fn app_window_options(title: &str, app_id: &str, wanted: Size<Pixels>, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, wanted, cx))),
        window_min_size: Some(size(px(860.), px(620.))),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(title.to_owned())),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(13.))),
        }),
        app_owns_titlebar_drag: true,
        app_id: Some(app_id.to_owned()),
        // The picture fills the window, and what fills it does not have to be mixed with what is behind it.
        window_background: if cfg!(any(target_os = "windows", target_os = "macos")) {
            WindowBackgroundAppearance::Opaque
        } else {
            WindowBackgroundAppearance::Transparent
        },
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    }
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
        if self.in_the_dark {
            let white = |opacity| Hsla { a: opacity, ..gpui_kit::white() };
            let c = &mut style.colors;
            (c.text, c.text_secondary, c.text_tertiary) = (white(0.95), white(0.75), white(0.5));
            (c.subtle_hover, c.subtle_pressed, c.control, c.control_hover) =
                (white(0.12), white(0.08), white(0.12), white(0.2));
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
                    .pl(if style.platform == Platform::MacOs { px(84.) } else { px(20.) })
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
            .when(style.platform != Platform::MacOs, |this| this.child(window_buttons(&style, window)))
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

fn window_buttons(style: &Style, window: &Window) -> impl IntoElement {
    let middle = if window.is_maximized() { Control::Restore } else { Control::Maximize };
    let fluent = style.platform == Platform::Windows;
    let active = window.is_window_active();
    div().flex().flex_none().h_full().when(!fluent, |this| this.items_center().gap(px(10.)).pr(px(12.))).children(
        [Control::Minimize, middle, Control::Close].map(|control| {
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
        }),
    )
}

/// As tall as the title bar, right up in the corner, and a close button that turns red.
fn fluent_button(
    button: gpui_kit::Stateful<gpui_kit::Div>,
    control: Control,
    color: Hsla,
    style: &Style,
) -> gpui_kit::Stateful<gpui_kit::Div> {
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
            None => this.child(lucide(control, px(12.), color)),
        })
}

fn round_button(
    button: gpui_kit::Stateful<gpui_kit::Div>,
    control: Control,
    color: Hsla,
    style: &Style,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    button
        .size(px(24.))
        .rounded_full()
        .bg(style.colors.control)
        .hover(|this| this.bg(style.colors.control_hover))
        .active(|this| this.bg(style.colors.control_pressed))
        .child(lucide(control, px(14.), color))
}

fn lucide(control: Control, size: Pixels, color: Hsla) -> impl IntoElement {
    let name = match control {
        Control::Minimize => "minus",
        Control::Maximize => "square",
        Control::Restore => "copy",
        Control::Close => "x",
    };
    gpui_kit::svg().path(format!("icons/{name}.svg")).size(size).text_color(color)
}
