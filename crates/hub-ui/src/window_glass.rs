//! Windows look like those of macOS: a page is solid, and what is beside it is frosted, with a hint of the colors that are
//! behind the window. Whoever likes to see through all of it can choose that, see [`Transparency::High`].
//!
//! The system puts that together below what a window draws, live and also while the window moves, and the app never gets
//! to see it. All that a window does is not to cover it: its [`ground`](crate::ground) is only a tone. Sidebars and tabs
//! stand right on it, and what people read lies on a [`page_fill`]. Clear glass that bends light is for what floats, see
//! `glass.rs`.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, OnceLock},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    App, BorderStyle, Bounds, Corners, Global, Hsla, Pixels, RenderImage, Window, WindowId, black, canvas, fill, px,
    quad, white,
};
use hub_glass::{Behind, Edge, Light, Range, Shadow, Through};
use serde::{Deserialize, Serialize};

use crate::{ActiveStyle, Effects, Style, colors::clear_tone, effects, glass::paint_material, system::lets_through};

/// How much comes through windows. People can always turn it off for their whole system as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Transparency {
    /// One sees through the whole window, also where people read.
    High,
    /// As in macOS.
    #[default]
    Medium,
    Low,
    Off,
}

impl Global for Transparency {}

impl Transparency {
    /// How much of the tone of the theme lies in front, and what the glass behind that lets through. Little of light and
    /// dark, because of the words, and more of the colors. Words are checked against every color, see `colors.rs`.
    pub(crate) fn of_glass(self, dark: bool) -> (f32, Through) {
        // Not black itself, so that a dark desktop doesn't make a dark window black.
        let toward = if dark { 0.13 } else { 1. };
        let (tone, light, color) = match (self, dark) {
            (Self::High, true) => (0.4, 0.45, [2.1, 0.9, 2.3]),
            (Self::High, false) => (0.42, 0.5, [1.7; 3]),
            // Measured on macOS 27.
            (Self::Medium, true) => (0.62, 0.37, [1.05; 3]),
            (Self::Medium, false) => (0.75, 0.4, [1.6; 3]),
            (Self::Low, true) => (0.85, 0.3, [1.; 3]),
            (Self::Low, false) => (0.88, 0.3, [1.2; 3]),
            (Self::Off, _) => (1., 0., [0.; 3]),
        };
        (tone, Through { light, color, toward })
    }

    /// How soft what is behind becomes. Nobody should make out any shapes next to what they read, unless they want to.
    fn blur(self) -> f32 {
        if self == Self::High { 10. } else { 50. }
    }

    /// How much of its own color a page has, where people read and work, see [`page_fill`].
    pub(crate) fn of_page(self) -> f32 {
        if self == Self::High { 0.5 } else { 1. }
    }
}

/// How round the corners of a window are, as in macOS 27.
pub(crate) const RADIUS: f32 = 17.;

/// How much may come through windows, or `None` if somebody wants nothing to. Colors have to go with that.
pub(crate) fn wants_through(cx: &App) -> Option<Transparency> {
    let chosen = cx.try_global::<Transparency>().copied().unwrap_or_default();
    (can_see_through_windows() && chosen != Transparency::Off && lets_through(cx)).then_some(chosen)
}

/// How much comes through this window now, or `None` if nothing does, such as on a weak graphics card.
pub(crate) fn seen_through(window: &Window, cx: &App) -> Option<Transparency> {
    let is_strong = behind_windows().is_some() || effects(window, cx) == Effects::All;
    wants_through(cx).filter(|_| is_strong)
}

/// Whether [`Transparency`] does something on this system.
pub fn can_see_through_windows() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos")) || behind_windows().is_some()
}

/// A picture that stands in for everything behind a window, to look at the glass where the system shows nothing through
/// windows, such as in tests: `HUB_BEHIND=desktop.jpg`.
fn behind_windows() -> Option<Arc<RenderImage>> {
    static PICTURE: LazyLock<Option<Arc<RenderImage>>> = LazyLock::new(|| {
        let mut picture = image::open(std::env::var_os("HUB_BEHIND")?).ok()?.into_rgba8();
        picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
    });
    PICTURE.clone()
}

/// Paints the pane that a window is. It is dark `by_night`, whatever the time.
pub(crate) fn paint_window(
    much: Transparency,
    by_night: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let pane = pane_of(window, cx);
    if std::mem::replace(&mut pane.by_night, by_night) != by_night || pane.much != Some(much) {
        // The system has the other half of it.
        window.defer(cx, fit);
    }
    let style = &style_of(by_night, cx);
    let is_active = window.is_window_active();
    // A window that nobody uses steps back: there is less light on it, and a little less comes through.
    let (tone, through) = clear_tone(style.colors.window, style.dark, much);
    let tone = Hsla { a: if is_active { tone.a } else { tone.a + 0.2 * (1. - tone.a) }, ..tone };
    let Some(picture) = behind_windows().filter(|_| crate::glass::is_glass(window, cx)) else {
        return window.paint_quad(fill(bounds, tone));
    };
    // The system does this otherwise.
    let whole = Bounds { origin: Default::default(), size: window.viewport_size() };
    let _ = window.paint_image(whole, whole, Corners::default(), picture, 0, false);
    let (unit, tint) = (window.scale_factor(), tone.to_rgb());
    let material = hub_glass::Glass {
        behind: Behind::Drawn,
        unit,
        corners: [0.; 4],
        blur: much.blur() * unit,
        tint: [tint.r, tint.g, tint.b, tint.a],
        ground: [tint.r, tint.g, tint.b, 1.],
        range: Range::Whole,
        through,
        edge: Edge::default(),
        outline: 0.,
        sides: 0.,
        shadow: Shadow::default(),
        light: Light::default(),
    };
    paint_material(material, bounds, window);
}

/// Paints a window that nothing comes through.
pub(crate) fn paint_solid(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    if pane_of(window, cx).much.is_some() {
        window.defer(cx, fit);
    }
    window.paint_quad(fill(bounds, cx.style().colors.window));
}

/// The style that decides what a window is made of.
fn style_of(by_night: bool, cx: &App) -> Arc<Style> {
    let own = cx.style();
    if by_night && !own.dark { Arc::new(own.by_night(cx)) } else { own }
}

/// The thin line around a window, which sets it off from one behind it. Every window has it once, as the last thing in it.
/// The system draws one only around corners that are less round than ours.
pub fn window_line() -> impl IntoElement {
    let paint = |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
        if !has_glass(window, cx) || !is_round(window) {
            return;
        }
        let thin = px(1. / window.scale_factor());
        let mut line = |inset: Pixels, color: Hsla| {
            let corners = Corners::all(px(RADIUS) - inset);
            let nothing = gpui_kit::transparent_black();
            window.paint_quad(quad(bounds.inset(inset), corners, nothing, thin, color, BorderStyle::Solid));
        };
        if cx.style().dark {
            line(px(0.), black().opacity(0.55));
            line(thin, white().opacity(0.12));
        } else {
            line(px(0.), black().opacity(0.23));
        }
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}

/// Where people read and work: a calmer place on the glass of the window. Put it in like [`ground`](crate::ground).
pub fn page_fill(radius: Pixels) -> impl IntoElement {
    let paint = move |bounds, (), window: &mut Window, cx: &mut App| {
        window.paint_quad(fill(bounds, cx.style().colors.page).corner_radii(radius));
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}

/// Whether a window has glass of ours behind it, and not what the system has for everybody.
fn has_glass(window: &Window, cx: &App) -> bool {
    #[cfg(target_os = "windows")]
    {
        let panes = cx.try_global::<Panes>();
        panes.and_then(|all| all.0.get(&window.window_handle().window_id())).is_some_and(|pane| pane.glass.is_some())
    }
    #[cfg(not(target_os = "windows"))]
    {
        behind_windows().is_some() && crate::glass::is_glass(window, cx)
    }
}

/// Whether a window has round corners. One that fills the screen has none.
fn is_round(window: &Window) -> bool {
    !window.is_maximized() && !window.is_fullscreen() && !is_snapped(window)
}

/// Whether a window fills a half or a quarter of the screen because somebody has put it there.
fn is_snapped(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::IsWindowArranged;
        // SAFETY: only asks.
        #[allow(unsafe_code)]
        crate::window::native(window).is_some_and(|handle| unsafe { IsWindowArranged(handle) }.as_bool())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        false
    }
}

/// Where the app notes that it is about to use the glass of the system for the first time, see [`remember_glass_in`].
static NOTE: OnceLock<PathBuf> = OnceLock::new();

/// The glass rests on something that Windows has for itself and tells nobody about. Should an update ever make it fail so
/// badly that the app ends, it finds this note the next time and does without.
pub fn remember_glass_in(file: PathBuf) {
    let _ = NOTE.set(file);
}

/// The glass that the system puts behind each window.
#[derive(Default)]
struct Panes(HashMap<WindowId, Pane>);

impl Global for Panes {}

#[derive(Default)]
struct Pane {
    by_night: bool,
    much: Option<Transparency>,
    #[cfg(target_os = "windows")]
    glass: Option<hub_glass::screen::ScreenGlass>,
}

fn pane_of<'a>(window: &Window, cx: &'a mut App) -> &'a mut Pane {
    cx.default_global::<Panes>().0.entry(window.window_handle().window_id()).or_default()
}

/// Forgets a window that is closed.
pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Panes>().0.remove(&window);
}

/// Gives a window its glass, or takes it away. Has to happen again when its size or its screen changes.
pub(crate) fn fit(window: &mut Window, cx: &mut App) {
    if !cfg!(any(target_os = "windows", target_os = "macos")) {
        return;
    }
    let much = seen_through(window, cx);
    let id = window.window_handle().window_id();
    let mut pane = cx.default_global::<Panes>().0.remove(&id).unwrap_or_default();
    let is_new = pane.much != much;
    pane.much = much;
    #[cfg(target_os = "windows")]
    {
        let style = style_of(pane.by_night, cx);
        windows_11::fit(&mut pane, is_new, &style, window);
    }
    #[cfg(target_os = "macos")]
    if is_new {
        use gpui_kit::WindowBackgroundAppearance::{Blurred, Opaque};
        window.set_background_appearance(if much.is_some() { Blurred } else { Opaque });
    }
    if is_new {
        crate::window::paint_root(much.is_none(), window, cx);
    }
    cx.default_global::<Panes>().0.insert(id, pane);
}

#[cfg(target_os = "windows")]
mod windows_11 {
    use std::{
        fs,
        path::Path,
        sync::OnceLock,
        thread,
        time::{Duration, SystemTime},
    };

    use gpui_kit::{
        Window,
        WindowBackgroundAppearance::{Blurred, Opaque, Transparent},
    };
    use hub_glass::screen::{Look, ScreenGlass};
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
    };

    use super::{NOTE, Pane, RADIUS, is_round};
    use crate::{Style, colors::clear_tone};

    pub fn fit(pane: &mut Pane, is_new: bool, style: &Style, window: &mut Window) {
        let Some(much) = pane.much else {
            if is_new {
                pane.glass = None;
                window.set_background_appearance(Opaque);
                line_around(true, window);
            }
            return;
        };
        let unit = window.scale_factor();
        let look = Look {
            radius: if is_round(window) { (RADIUS * unit).round() } else { 0. },
            blur: much.blur() * unit,
            through: clear_tone(style.colors.window, style.dark, much).1,
            is_dark: style.dark,
            shadow: if window.is_window_active() { 1. } else { 0.77 },
        };
        if let Some(glass) = &pane.glass {
            if let Err(error) = glass.change(look) {
                tracing::warn!(%error, "the glass of a window doesn't change");
            }
            return;
        }
        if !is_new {
            return;
        }
        window.set_background_appearance(Transparent);
        line_around(false, window);
        pane.glass = crate::window::native(window).filter(|_| works()).and_then(|handle| {
            let made = ScreenGlass::new(handle, look);
            made.inspect_err(|error| tracing::warn!(%error, "windows are only blurred here")).ok()
        });
        if pane.glass.is_none() {
            window.set_background_appearance(Blurred);
        }
    }

    /// Windows draws a line around each window, which would be next to the light on the edge of the glass.
    fn line_around(is_there: bool, window: &Window) {
        let Some(handle) = crate::window::native(window) else { return };
        let color = if is_there { DWMWA_COLOR_DEFAULT } else { DWMWA_COLOR_NONE };
        // SAFETY: the window is open for as long as it is borrowed, and Windows only reads the number during the call.
        #[allow(unsafe_code)]
        let done = unsafe {
            DwmSetWindowAttribute(handle, DWMWA_BORDER_COLOR, (&raw const color).cast(), size_of_val(&color) as u32)
        };
        if let Err(error) = done {
            tracing::warn!(%error, "a window keeps the line around it");
        }
    }

    /// When the part of Windows that shows windows was changed last.
    fn windows_changed() -> Option<SystemTime> {
        let folder = std::env::var_os("SystemRoot")?;
        fs::metadata(Path::new(&folder).join("System32/dwmapi.dll")).ok()?.modified().ok()
    }

    /// Whether the glass did not end the app the last time. The note is there from right before the first window has it until
    /// a few seconds later, and says for which version of the app and of Windows that is: the next one may work.
    fn works() -> bool {
        static WORKS: OnceLock<bool> = OnceLock::new();
        *WORKS.get_or_init(|| {
            let Some(note) = NOTE.get() else { return true };
            let version = format!("{} {:?}", env!("CARGO_PKG_VERSION"), windows_changed());
            if fs::read_to_string(note).is_ok_and(|before| before == version) {
                tracing::warn!("the app ended the last time when windows became glass, so they are only blurred");
                return false;
            }
            if let Err(error) = fs::write(note, version) {
                tracing::warn!(%error, "nobody would know if the glass of windows ended the app");
            }
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(5));
                let _ = fs::remove_file(note);
            });
            true
        })
    }
}
