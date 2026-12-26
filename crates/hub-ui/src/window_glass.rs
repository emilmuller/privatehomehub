//! Windows are one pane of glass each. What is behind them comes through softly, and the round edge is clear and bends
//! it, as the edge of thick glass does.
//!
//! The system puts that together below what a window draws, live and also while the window moves, and the app never gets
//! to see it. All that a window does is not to cover it: its [`ground`](crate::ground) is only a tone, with the light on
//! the edge. Sidebars, toolbars and tabs stand right on it, and what people read lies on a [`page_fill`], where less
//! comes through. Glass on glass would only be hard to look at.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, OnceLock},
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Corners, Global, Hsla, Pixels, RenderImage, Window, WindowId, canvas, fill};
use hub_glass::{Behind, Edge, Light, Range, Shadow, Through};
use serde::{Deserialize, Serialize};

use crate::{ActiveStyle, Style, colors::clear_tone, glass::paint_material, system::lets_through};

/// How much comes through windows. People can always turn it off for their whole system as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Transparency {
    #[default]
    High,
    Medium,
    Low,
    Off,
}

impl Global for Transparency {}

impl Transparency {
    /// How much of the tone of the theme lies in front, and what the glass behind that lets through. Little of light and
    /// dark, because of the words, and most of the colors. Words are checked against every color, see `colors.rs`.
    pub(crate) fn of_glass(self, dark: bool) -> (f32, Through) {
        // Not black itself, so that a dark desktop doesn't make a dark window black.
        let toward = if dark { 0.12 } else { 1. };
        let (tone, light, color) = match (self, dark) {
            (Self::High, true) => (0.4, 0.45, [2.1, 0.9, 2.3]),
            (Self::Medium, true) => (0.7, 0.32, [2., 0.9, 2.1]),
            (Self::Low, true) => (0.82, 0.3, [1.8, 0.9, 1.8]),
            (Self::High, false) => (0.42, 0.5, [1.7; 3]),
            (Self::Medium, false) => (0.58, 0.4, [1.4; 3]),
            (Self::Low, false) => (0.75, 0.38, [1.1; 3]),
            (Self::Off, _) => (1., 0., [0.; 3]),
        };
        (tone, Through { light, color, toward })
    }

    /// How much of its own color a page has, where people read and work, see [`page_fill`].
    pub(crate) fn of_page(self) -> f32 {
        match self {
            Self::High => 0.5,
            Self::Medium => 0.6,
            Self::Low | Self::Off => 0.66,
        }
    }
}

/// How round the corners of a window are, as in macOS 27.
pub(crate) const RADIUS: f32 = 20.;
/// The edge of a window. The glass is thick and only a little round, so what is behind the edge looks larger there, as
/// through a lens, and nothing is turned over.
const EDGE: Edge = Edge { width: 26., height: 10., base: 40., apart: 0.06, shine: 0.85, sky: 0.55 };

/// How much comes through windows now, or `None` if nothing does.
pub(crate) fn seen_through(cx: &App) -> Option<Transparency> {
    let can = cfg!(any(target_os = "windows", target_os = "macos")) || behind_windows().is_some();
    let chosen = cx.try_global::<Transparency>().copied().unwrap_or_default();
    (can && chosen != Transparency::Off && lets_through(cx)).then_some(chosen)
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
    let pane = cx.default_global::<Panes>().0.entry(window.window_handle().window_id()).or_default();
    if std::mem::replace(&mut pane.by_night, by_night) != by_night {
        // The system has the other half of it.
        window.defer(cx, fit);
    }
    let style = &style_of(by_night, cx);
    let is_active = window.is_window_active();
    // A window that nobody uses steps back: there is less light on it, and a little less comes through.
    let (tone, through) = clear_tone(style.colors.window, style.dark, much);
    let tone = Hsla { a: if is_active { tone.a } else { tone.a + 0.2 * (1. - tone.a) }, ..tone };
    if !crate::glass::is_glass(window, cx) {
        return window.paint_quad(fill(bounds, tone));
    }
    let behind = behind_windows();
    if let Some(picture) = &behind {
        let whole = Bounds { origin: Default::default(), size: window.viewport_size() };
        let _ = window.paint_image(whole, whole, Corners::default(), picture.clone(), 0, false);
    }
    let behind = if behind.is_some() { Behind::Drawn } else { Behind::Screen };
    paint_material(material(behind, tone, through, style.dark, window), bounds, window);
}

/// The style that decides what a window is made of.
fn style_of(by_night: bool, cx: &App) -> Arc<Style> {
    let own = cx.style();
    if by_night && !own.dark { Arc::new(own.by_night(cx)) } else { own }
}

/// What a whole window is made of.
fn material(behind: Behind, tone: Hsla, through: Through, dark: bool, window: &Window) -> hub_glass::Glass {
    let unit = window.scale_factor();
    let is_round = is_round(window);
    let edge = if is_round { EDGE.times(unit) } else { Edge::default() };
    let shine = edge.shine * if window.is_window_active() { 1. } else { 0.45 } * if dark { 0.8 } else { 1. };
    let tint = tone.to_rgb();
    hub_glass::Glass {
        behind,
        unit,
        corners: [if is_round { RADIUS * unit } else { 0. }; 4],
        blur: BLUR * unit,
        tint: [tint.r, tint.g, tint.b, tint.a],
        ground: [tint.r, tint.g, tint.b, 1.],
        range: Range::Whole,
        through,
        edge: Edge { shine, ..edge },
        outline: 0.,
        shadow: Shadow::default(),
        light: Light::default(),
    }
}

/// The light on the edge of a window alone, for one that is filled with a picture. Put it in after the picture, which then
/// looks as if it was behind the same glass as everything else.
pub fn edge_light() -> impl IntoElement {
    let paint = |bounds, (), window: &mut Window, cx: &mut App| {
        if seen_through(cx).is_some() && is_round(window) && crate::glass::is_glass(window, cx) {
            let nothing = gpui_kit::transparent_black();
            paint_material(material(Behind::Screen, nothing, Through::WHOLE, true, window), bounds, window);
        }
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}

/// How soft what is behind becomes.
const BLUR: f32 = 7.;

/// Where people read and work: a calmer place on the glass of the window. Put it in like [`ground`](crate::ground).
pub fn page_fill(radius: Pixels) -> impl IntoElement {
    let paint = move |bounds, (), window: &mut Window, cx: &mut App| {
        window.paint_quad(fill(bounds, cx.style().colors.page).corner_radii(radius));
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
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

/// Forgets a window that is closed.
pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Panes>().0.remove(&window);
}

/// Gives a window its glass, or takes it away. Has to happen again when its size or its screen changes.
pub(crate) fn fit(window: &mut Window, cx: &mut App) {
    if !cfg!(any(target_os = "windows", target_os = "macos")) {
        return;
    }
    let much = seen_through(cx);
    let id = window.window_handle().window_id();
    let mut pane = cx.default_global::<Panes>().0.remove(&id).unwrap_or_default();
    let is_new = pane.much != much;
    pane.much = much;
    #[cfg(target_os = "windows")]
    windows_11::fit(&mut pane, is_new, &style_of(pane.by_night, cx), window);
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
    use hub_glass::{
        Edge,
        screen::{Look, ScreenGlass},
    };
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
    };

    use super::{BLUR, EDGE, NOTE, Pane, RADIUS, is_round};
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
        let (radius, edge) = if is_round(window) { (RADIUS, EDGE) } else { (0., Edge::default()) };
        let look = Look {
            radius: (radius * unit).round(),
            edge: edge.times(unit),
            blur: BLUR * unit,
            through: clear_tone(style.colors.window, style.dark, much).1,
            shadow: if window.is_window_active() { 1. } else { 0.6 },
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
