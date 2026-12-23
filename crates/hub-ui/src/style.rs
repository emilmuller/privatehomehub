use std::{borrow::Cow, sync::Arc};

use gpui_kit::component::Theme;
use gpui_kit::{
    App, Background, Context, FontWeight, Global, Hsla, Pixels, SharedString, Styled, Subscription, Window,
    WindowAppearance, linear_color_stop, linear_gradient, px, rgba,
};

use serde::{Deserialize, Serialize};

use crate::house::{Place, Sky, Weather};

/// Decides about the window buttons, the order of buttons in a dialog and the like. The look is the same everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    MacOs,
    Gnome,
}

impl Platform {
    fn current() -> Self {
        match std::env::var("HUB_STYLE").as_deref() {
            Ok("windows") => Self::Windows,
            Ok("macos") => Self::MacOs,
            Ok("gnome") => Self::Gnome,
            _ if cfg!(target_os = "windows") => Self::Windows,
            _ if cfg!(target_os = "macos") => Self::MacOs,
            _ => Self::Gnome,
        }
    }
}

/// When the app is light and when it is dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// Light by day, and dark once the sun is down where the home is. A system that is set to dark stays dark.
    #[default]
    Sky,
    Light,
    Dark,
}

impl Global for Appearance {}

/// What is outside the home, as soon as the app knows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Outside {
    pub place: Option<Place>,
    pub weather: Option<Weather>,
}

impl Global for Outside {}

impl Outside {
    pub fn get(cx: &App) -> Self {
        *cx.global()
    }
}

/// Something nice to know about the sky over the home, when there is anything to say.
pub fn outlook(cx: &App) -> Option<String> {
    let Outside { place, weather } = Outside::get(cx);
    let weather = weather.map(Weather::words);
    let sun = Sky::outlook(&jiff::ZonedDateTime::now(), place);
    let words: Vec<String> = weather.into_iter().chain(sun).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Where the home is, if the app knows.
pub fn home_place(cx: &App) -> Option<Place> {
    Outside::get(cx).place
}

/// Tells the sky where to be. Without this it goes by the time zone.
pub fn set_place(place: Option<Place>, cx: &mut App) {
    set_outside(Outside { place, ..Outside::get(cx) }, cx);
}

/// Tells the sky what the weather is. Without this it is fine, and in a cold winter it snows a little.
pub fn set_weather(weather: Option<Weather>, cx: &mut App) {
    set_outside(Outside { weather: Weather::pretended().or(weather), ..Outside::get(cx) }, cx);
}

/// Everything that is painted again costs something, so only when there is a difference.
fn set_outside(outside: Outside, cx: &mut App) {
    if outside != Outside::get(cx) {
        cx.set_global(outside);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub text_disabled: Hsla,

    /// Lamplight. For what is selected, and for the one thing to do.
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_pressed: Hsla,
    pub on_accent: Hsla,
    /// The accent colour, adjusted so that it reads well as text.
    pub accent_text: Hsla,
    /// A breath of lamplight, behind what is selected.
    pub glow: Hsla,
    pub glow_border: Hsla,

    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_pressed: Hsla,
    pub control_disabled: Hsla,
    pub control_border: Hsla,
    /// The edge of a control that light falls on.
    pub control_edge: Hsla,
    pub field: Hsla,
    pub field_focused: Hsla,
    pub field_edge: Hsla,

    pub subtle_hover: Hsla,
    pub subtle_pressed: Hsla,
    pub divider: Hsla,

    /// Behind everything, until the picture is there.
    pub window: Hsla,
    /// Where the work is done: lies on the frame of the window and fills it to the edges.
    pub pane: Hsla,
    /// A list beside it.
    pub side: Hsla,
    /// Lies over the blurred picture, so that text on it reads well.
    pub mist: Hsla,
    /// Glass: what holds things that belong together.
    pub card: Hsla,
    pub card_border: Hsla,
    pub card_shadow: Hsla,
    /// Solid surface for things that float, such as menus.
    pub flyout: Hsla,

    pub critical: Hsla,
    pub critical_background: Hsla,
    pub caution: Hsla,
    pub caution_background: Hsla,
    pub success: Hsla,
    pub success_background: Hsla,
    pub info_background: Hsla,

    pub focus_outer: Hsla,
    pub focus_inner: Hsla,
}

impl Colors {
    /// Lamplight on something solid, brightest at the top.
    pub fn lamp(&self) -> Background {
        let lighter = Hsla { l: (self.accent.l + 0.05).min(0.93), ..self.accent };
        linear_gradient(180., linear_color_stop(lighter, 0.), linear_color_stop(self.accent, 1.))
    }

    /// Something selected in a list, brightest where the eye starts to read.
    pub fn glow_along(&self) -> Background {
        linear_gradient(90., linear_color_stop(self.glow, 0.), linear_color_stop(self.glow.opacity(0.35), 1.))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub control_height: Pixels,
    pub control_radius: Pixels,
    pub button_radius: Pixels,
    pub card_radius: Pixels,
    /// One line of a list.
    pub row_height: Pixels,
    /// The strip of icons at the edge of a main window.
    pub rail_width: Pixels,
    pub title_bar_height: Pixels,

    pub caption: Pixels,
    pub body: Pixels,
    pub subtitle: Pixels,
    pub title: Pixels,
    pub display: Pixels,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub platform: Platform,
    pub dark: bool,
    pub colors: Colors,
    pub metrics: Metrics,
    pub text_font: SharedString,
    pub display_font: SharedString,
    pub mono_font: SharedString,
    /// The system's own font for window buttons, when it has one.
    pub(crate) window_font: Option<SharedString>,
}

pub(crate) struct ActiveStyleGlobal(Arc<Style>);

impl Global for ActiveStyleGlobal {}

pub trait ActiveStyle {
    fn style(&self) -> Arc<Style>;
}

impl ActiveStyle for App {
    fn style(&self) -> Arc<Style> {
        self.global::<ActiveStyleGlobal>().0.clone()
    }
}

/// Onest where the system has no font of its own for reading, Fraunces for greetings and large numbers.
const FONTS: [&[u8]; 5] = [
    include_bytes!("../fonts/Onest-Regular.ttf"),
    include_bytes!("../fonts/Onest-Medium.ttf"),
    include_bytes!("../fonts/Onest-SemiBold.ttf"),
    include_bytes!("../fonts/Fraunces-Regular.ttf"),
    include_bytes!("../fonts/Fraunces-Medium.ttf"),
];

pub(crate) fn init(cx: &mut App) {
    if let Err(error) = cx.text_system().add_fonts(FONTS.map(Cow::Borrowed).to_vec()) {
        tracing::error!(%error, "the fonts of the app could not be loaded");
    }
    cx.set_global(Appearance::default());
    cx.set_global(Outside { place: None, weather: Weather::pretended() });
    apply(cx.window_appearance(), cx);
}

impl Style {
    /// Keeps a window in step with the system and with the sky. Lasts as long as what it returns.
    pub fn follow_system<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> [Subscription; 4] {
        apply(window.appearance(), cx);
        let again = |_: &mut V, window: &mut Window, cx: &mut Context<V>| apply(window.appearance(), cx);
        [
            cx.observe_window_appearance(window, again),
            // Some settings change without any signal, but nobody can change them without leaving the window.
            cx.observe_window_activation(window, move |this, window, cx| {
                if window.is_window_active() {
                    again(this, window, cx);
                }
            }),
            cx.observe_global_in::<Appearance>(window, again),
            cx.observe_global_in::<Outside>(window, again),
        ]
    }

    fn new(platform: Platform, dark: bool, fonts: &[String]) -> Self {
        let installed = |names: &[&'static str]| names.iter().copied().find(|name| fonts.iter().any(|f| f == name));
        // What the rest of the desktop is written in. An app in another font looks like a page from somewhere else.
        let text = match platform {
            Platform::Windows => ["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"].as_slice(),
            Platform::MacOs => &["SF Pro Text", ".AppleSystemUIFont"],
            Platform::Gnome => &["Adwaita Sans", "Cantarell"],
        };
        let mono = ["Cascadia Mono", "SF Mono", "Adwaita Mono", "Consolas", "Menlo", "DejaVu Sans Mono"];
        Self {
            platform,
            dark,
            colors: if dark { evening() } else { day() },
            metrics: Metrics {
                control_height: px(30.),
                control_radius: px(6.),
                button_radius: px(6.),
                card_radius: px(9.),
                row_height: px(32.),
                rail_width: px(72.),
                title_bar_height: px(46.),
                caption: px(12.),
                body: px(13.5),
                subtitle: px(15.),
                title: px(22.),
                display: px(50.),
            },
            text_font: installed(text).unwrap_or("Onest").into(),
            display_font: "Fraunces".into(),
            mono_font: installed(&mono).unwrap_or(".SystemUIFont").into(),
            window_font: (platform == Platform::Windows)
                .then(|| installed(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]))
                .flatten()
                .map(SharedString::from),
        }
    }
}

/// Call this now and then, because the sun goes down without telling anybody.
pub(crate) fn apply(system: WindowAppearance, cx: &mut App) {
    cx.set_reduce_motion(!wants_motion());
    let wanted = match std::env::var("HUB_THEME").as_deref() {
        Ok("dark") => Appearance::Dark,
        Ok("light") => Appearance::Light,
        _ => *cx.global::<Appearance>(),
    };
    let dark = match wanted {
        Appearance::Dark => true,
        Appearance::Light => false,
        Appearance::Sky => {
            matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark)
                || Sky::now(Outside::get(cx)).is_dark()
        }
    };
    let style = Style::new(Platform::current(), dark, &cx.text_system().all_font_names());
    if cx.try_global::<ActiveStyleGlobal>().is_some_and(|current| *current.0 == style) {
        return;
    }

    // Text fields, menus and dialogs come from gpui-component, which has a theme of its own.
    let theme = if dark { WindowAppearance::Dark } else { WindowAppearance::Light };
    Theme::change(theme, None, cx);
    Theme::update(cx, |theme| {
        let colors = &style.colors;
        theme.font_family = style.text_font.clone();
        theme.mono_font_family = style.mono_font.clone();
        theme.font_size = style.metrics.body;
        theme.radius = style.metrics.control_radius;
        theme.radius_lg = style.metrics.card_radius;
        theme.focus_ring = false;
        theme.colors.foreground = colors.text;
        theme.colors.muted_foreground = colors.text_tertiary;
        theme.colors.background = colors.window;
        theme.colors.caret = colors.accent_text;
        theme.colors.selection = colors.accent.opacity(if style.dark { 0.32 } else { 0.45 });
        theme.colors.border = colors.control_border;
        theme.colors.popover = colors.flyout;
        theme.colors.popover_foreground = colors.text;
        theme.colors.accent = colors.subtle_hover;
        theme.colors.accent_foreground = colors.text;
        theme.colors.switch = colors.text_disabled;
        theme.colors.overlay = Hsla { a: if style.dark { 0.55 } else { 0.3 }, ..rgb(0x0a0e22) };
        theme.colors.primary = colors.accent;
        theme.colors.primary_foreground = colors.on_accent;
        theme.colors.scrollbar = gpui_kit::transparent_black();
        theme.colors.scrollbar_thumb = colors.text_disabled;
        theme.colors.scrollbar_thumb_hover = colors.text_tertiary;
    });
    cx.set_global(ActiveStyleGlobal(Arc::new(style)));
    cx.refresh_windows();
}

/// Whether the system is set to show animations.
fn wants_motion() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::UI::ViewManagement::UISettings;
        UISettings::new().and_then(|settings| settings.AnimationsEnabled()).unwrap_or(true)
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

fn rgb(value: u32) -> Hsla {
    rgba(value << 8 | 0xff).into()
}

/// A colour that lets through what is behind it.
fn clear(value: u32, opacity: f32) -> Hsla {
    Hsla { a: opacity, ..rgb(value) }
}

fn evening() -> Colors {
    const LIGHT: u32 = 0xffffff;
    const LAMP: u32 = 0xffce85;
    const NIGHT: u32 = 0x0a0e22;
    Colors {
        text: rgb(0xf4f1ea),
        text_secondary: clear(0xece8f5, 0.72),
        text_tertiary: clear(0xece8f5, 0.52),
        text_disabled: clear(0xece8f5, 0.34),
        accent: rgb(0xffc873),
        accent_hover: rgb(0xffd48f),
        accent_pressed: rgb(0xf2b45c),
        on_accent: rgb(0x3a2205),
        accent_text: rgb(LAMP),
        glow: clear(0xffc46e, 0.17),
        glow_border: clear(0xffcd82, 0.24),
        control: clear(LIGHT, 0.08),
        control_hover: clear(0xffd696, 0.17),
        control_pressed: clear(0xffd696, 0.10),
        control_disabled: clear(LIGHT, 0.04),
        control_border: clear(LIGHT, 0.10),
        control_edge: clear(LIGHT, 0.12),
        field: clear(NIGHT, 0.34),
        field_focused: clear(NIGHT, 0.52),
        field_edge: clear(LIGHT, 0.13),
        subtle_hover: clear(LIGHT, 0.075),
        subtle_pressed: clear(LIGHT, 0.045),
        divider: clear(LIGHT, 0.08),
        window: rgb(0x121832),
        pane: rgb(0x181d38),
        side: rgb(0x141930),
        mist: clear(NIGHT, 0.62),
        card: clear(0x2a3160, 0.40),
        card_border: clear(LIGHT, 0.09),
        card_shadow: clear(0x03061a, 0.5),
        flyout: rgb(0x1e2446),
        critical: rgb(0xffa199),
        critical_background: clear(0xff6e62, 0.15),
        caution: rgb(0xf8cf5c),
        caution_background: clear(0xf8cf5c, 0.12),
        success: rgb(0x93dfb4),
        success_background: clear(0x6edca0, 0.13),
        info_background: clear(LIGHT, 0.06),
        focus_outer: rgb(LAMP),
        focus_inner: clear(NIGHT, 0.9),
    }
}

fn day() -> Colors {
    const LIGHT: u32 = 0xffffff;
    const INK: u32 = 0x1d2440;
    Colors {
        text: rgb(INK),
        text_secondary: clear(INK, 0.74),
        text_tertiary: clear(INK, 0.58),
        text_disabled: clear(INK, 0.38),
        accent: rgb(0xffb547),
        accent_hover: rgb(0xffc062),
        accent_pressed: rgb(0xf3a432),
        on_accent: rgb(0x331d04),
        accent_text: rgb(0x964a08),
        glow: clear(0xffe0a8, 0.82),
        glow_border: clear(0xe09a3a, 0.38),
        control: clear(LIGHT, 0.66),
        control_hover: rgb(0xfff4df),
        control_pressed: rgb(0xffe9c6),
        control_disabled: clear(LIGHT, 0.32),
        control_border: clear(0x3c3260, 0.10),
        control_edge: clear(LIGHT, 0.9),
        field: clear(LIGHT, 0.7),
        field_focused: rgb(LIGHT),
        field_edge: clear(0x282850, 0.16),
        subtle_hover: clear(0x3c3264, 0.06),
        subtle_pressed: clear(0x3c3264, 0.10),
        divider: clear(0x282850, 0.09),
        window: rgb(0xe9eef7),
        pane: rgb(0xfdfdfe),
        side: rgb(0xf5f7fb),
        mist: clear(0xfaf8f5, 0.70),
        card: clear(LIGHT, 0.56),
        card_border: clear(LIGHT, 0.78),
        card_shadow: clear(0x283c6e, 0.22),
        flyout: rgb(0xfdfcfa),
        critical: rgb(0xae241c),
        critical_background: clear(0xe64632, 0.11),
        caution: rgb(0x835000),
        caution_background: clear(0xffbe3c, 0.24),
        success: rgb(0x1a6743),
        success_background: clear(0x28aa6e, 0.15),
        info_background: clear(0x3c3c78, 0.06),
        focus_outer: rgb(0xb8620e),
        focus_inner: clear(LIGHT, 0.85),
    }
}

/// The type ramp. Sizes, weights and fonts that belong together.
pub trait StyledText: Styled + Sized {
    fn text_caption(self, style: &Style) -> Self {
        self.text_size(style.metrics.caption).line_height(px(16.)).text_color(style.colors.text_secondary)
    }

    fn text_body(self, style: &Style) -> Self {
        self.text_size(style.metrics.body).line_height(px(19.)).text_color(style.colors.text)
    }

    /// For emoji that stand alone. Other fonts have some of them too, but only in black.
    fn text_emoji(self) -> Self {
        self.font_family(if cfg!(windows) {
            "Segoe UI Emoji"
        } else if cfg!(target_os = "macos") {
            "Apple Color Emoji"
        } else {
            "Noto Color Emoji"
        })
    }

    fn text_strong(self, style: &Style) -> Self {
        self.text_body(style).font_weight(FontWeight::SEMIBOLD)
    }

    fn text_subtitle(self, style: &Style) -> Self {
        self.text_strong(style).text_size(style.metrics.subtitle)
    }

    fn text_title(self, style: &Style) -> Self {
        let size = style.metrics.title;
        self.text_strong(style).text_size(size).line_height(size * 1.3)
    }

    fn text_display(self, style: &Style) -> Self {
        self.heading(style, style.metrics.display)
    }

    /// The display font in any size. Small sizes get a cut that holds up at that size.
    fn heading(self, style: &Style, size: Pixels) -> Self {
        self.font_family(style.display_font.clone())
            .text_size(size)
            // As high as the font is, or the lower part of a g goes missing where something is cut to fit.
            .line_height(size * 1.24)
            .font_weight(if size < px(30.) { FontWeight::MEDIUM } else { FontWeight::NORMAL })
            .text_color(style.colors.text)
    }
}

impl<T: Styled + Sized> StyledText for T {}
