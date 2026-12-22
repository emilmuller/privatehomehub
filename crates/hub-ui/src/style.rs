use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::{
    App, Context, FontWeight, Global, Hsla, Pixels, SharedString, Styled, Subscription, Window, WindowAppearance, px,
    rgba,
};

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

    /// True when this really is the platform, and not a preview of it on another one.
    fn is_real(self) -> bool {
        match self {
            Self::Windows => cfg!(target_os = "windows"),
            Self::MacOs => cfg!(target_os = "macos"),
            Self::Gnome => !cfg!(any(target_os = "windows", target_os = "macos")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub text_disabled: Hsla,

    /// What the user picked in their system settings.
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_pressed: Hsla,
    pub on_accent: Hsla,
    /// The accent colour, adjusted so that it reads well as text.
    pub accent_text: Hsla,

    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_pressed: Hsla,
    pub control_disabled: Hsla,
    pub control_border: Hsla,
    /// The lower edge of a control, which carries a bit more weight.
    pub control_edge: Hsla,
    pub field: Hsla,
    pub field_focused: Hsla,
    pub field_edge: Hsla,

    pub subtle_hover: Hsla,
    pub subtle_pressed: Hsla,
    pub divider: Hsla,

    /// The window itself. Transparent where the system paints a material behind it.
    pub window: Hsla,
    /// The page on top of the window.
    pub layer: Hsla,
    pub layer_border: Hsla,
    pub card: Hsla,
    pub card_border: Hsla,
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

#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub control_height: Pixels,
    pub control_radius: Pixels,
    pub button_radius: Pixels,
    pub card_radius: Pixels,
    pub nav_height: Pixels,
    pub nav_width: Pixels,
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
    /// The system's own icon font, when it has one.
    pub icon_font: Option<SharedString>,
}

struct ActiveStyleGlobal(Arc<Style>);

impl Global for ActiveStyleGlobal {}

pub trait ActiveStyle {
    fn style(&self) -> Arc<Style>;
}

impl ActiveStyle for App {
    fn style(&self) -> Arc<Style> {
        self.global::<ActiveStyleGlobal>().0.clone()
    }
}

pub(crate) fn init(cx: &mut App) {
    apply(cx.window_appearance(), cx);
}

impl Style {
    /// Keeps a window in step with the system: light or dark, and the accent colour. Lasts as long as what it
    /// returns.
    pub fn follow_system<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> [Subscription; 2] {
        apply(window.appearance(), cx);
        [
            cx.observe_window_appearance(window, |_, window, cx| apply(window.appearance(), cx)),
            // The accent colour changes without any signal, but nobody can change it without leaving the window.
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    apply(window.appearance(), cx);
                }
            }),
        ]
    }

    fn new(platform: Platform, dark: bool, fonts: &[String]) -> Self {
        let first = |names: &[&str]| {
            let found = names.iter().find(|name| fonts.iter().any(|font| font == *name));
            SharedString::from(found.copied().unwrap_or(".SystemUIFont").to_owned())
        };
        let (text_font, display_font, mono_font) = match platform {
            Platform::Windows => (
                first(&["Segoe UI Variable Text", "Segoe UI", "Selawik", "Inter"]),
                first(&["Segoe UI Variable Display", "Segoe UI", "Selawik", "Inter Display", "Inter"]),
                first(&["Cascadia Mono", "Consolas", "DejaVu Sans Mono"]),
            ),
            Platform::MacOs => {
                (first(&[".SystemUIFont"]), first(&[".SystemUIFont"]), first(&["SF Mono", "Menlo", "DejaVu Sans Mono"]))
            }
            Platform::Gnome => (
                first(&["Adwaita Sans", "Inter", "Cantarell"]),
                first(&["Adwaita Sans", "Inter Display", "Inter", "Cantarell"]),
                first(&["Adwaita Mono", "Source Code Pro", "DejaVu Sans Mono"]),
            ),
        };
        let icon_font = (platform == Platform::Windows)
            .then(|| {
                ["Segoe Fluent Icons", "Segoe MDL2 Assets"].into_iter().find(|name| fonts.iter().any(|f| f == name))
            })
            .flatten()
            .map(SharedString::from);
        Self {
            platform,
            dark,
            colors: colors(platform, dark, &Accent::of(platform)),
            metrics: metrics(platform),
            text_font,
            display_font,
            mono_font,
            icon_font,
        }
    }
}

fn apply(appearance: WindowAppearance, cx: &mut App) {
    let dark = match std::env::var("HUB_THEME").as_deref() {
        Ok("dark") => true,
        Ok("light") => false,
        _ => matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark),
    };
    let style = Style::new(Platform::current(), dark, &cx.text_system().all_font_names());
    if cx.try_global::<ActiveStyleGlobal>().is_some_and(|current| *current.0 == style) {
        return;
    }

    // The text fields come from gpui-component, which has a theme of its own.
    Theme::change(appearance, None, cx);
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
        theme.colors.caret = colors.text;
        theme.colors.selection = Hsla { a: if style.dark { 0.45 } else { 0.35 }, ..colors.accent };
        theme.colors.border = colors.control_border;
        theme.colors.popover = colors.flyout;
        theme.colors.popover_foreground = colors.text;
        theme.colors.accent = colors.subtle_hover;
        theme.colors.accent_foreground = colors.text;
        theme.colors.switch = colors.text_disabled;
        theme.colors.overlay = gpui_kit::black().opacity(if style.dark { 0.45 } else { 0.28 });
        theme.colors.primary = colors.accent;
        theme.colors.primary_foreground = colors.on_accent;
        theme.colors.scrollbar = gpui_kit::transparent_black();
        theme.colors.scrollbar_thumb = colors.text_disabled;
        theme.colors.scrollbar_thumb_hover = colors.text_tertiary;
    });
    cx.set_global(ActiveStyleGlobal(Arc::new(style)));
    cx.refresh_windows();
}

/// The shades of the accent colour that Windows works with. Other platforms use one shade per theme.
struct Accent {
    base: Hsla,
    light: Hsla,
    lighter: Hsla,
    dark: Hsla,
    darker: Hsla,
}

impl Accent {
    fn of(platform: Platform) -> Self {
        #[cfg(target_os = "windows")]
        if platform == Platform::Windows
            && let Some(accent) = Self::from_windows()
        {
            return accent;
        }
        let shades = |base, light, lighter, dark, darker| Self {
            base: hex(base),
            light: hex(light),
            lighter: hex(lighter),
            dark: hex(dark),
            darker: hex(darker),
        };
        match platform {
            Platform::Windows => shades(0x0078d4, 0x60cdff, 0x99ebff, 0x005fb8, 0x003e92),
            Platform::MacOs => shades(0x007aff, 0x0a84ff, 0x409cff, 0x007aff, 0x0060df),
            Platform::Gnome => shades(0x3584e4, 0x3584e4, 0x81d0ff, 0x3584e4, 0x0461be),
        }
    }

    #[cfg(target_os = "windows")]
    fn from_windows() -> Option<Self> {
        use windows::UI::ViewManagement::{UIColorType, UISettings};
        let settings = UISettings::new().ok()?;
        let shade = |kind| {
            let color = settings.GetColorValue(kind).ok()?;
            Some(hex(u32::from(color.R) << 16 | u32::from(color.G) << 8 | u32::from(color.B)))
        };
        Some(Self {
            base: shade(UIColorType::Accent)?,
            light: shade(UIColorType::AccentLight2)?,
            lighter: shade(UIColorType::AccentLight3)?,
            dark: shade(UIColorType::AccentDark1)?,
            darker: shade(UIColorType::AccentDark2)?,
        })
    }
}

fn hex(rgb: u32) -> Hsla {
    rgba(rgb << 8 | 0xff).into()
}

/// Red, green, blue and opacity.
fn clear(rgba_value: u32) -> Hsla {
    rgba(rgba_value).into()
}

fn faded(color: Hsla, opacity: f32) -> Hsla {
    Hsla { a: color.a * opacity, ..color }
}

fn colors(platform: Platform, dark: bool, accent: &Accent) -> Colors {
    // Only the real thing has a material behind the window.
    let window = |solid| if platform.is_real() && platform != Platform::Gnome { clear(0) } else { hex(solid) };
    match (platform, dark) {
        // Values from the WinUI 3 theme resources.
        (Platform::Windows, true) => Colors {
            text: clear(0xffffffff),
            text_secondary: clear(0xffffffc5),
            text_tertiary: clear(0xffffff87),
            text_disabled: clear(0xffffff5d),
            accent: accent.light,
            accent_hover: faded(accent.light, 0.9),
            accent_pressed: faded(accent.light, 0.8),
            on_accent: hex(0x000000),
            accent_text: accent.lighter,
            control: clear(0xffffff0f),
            control_hover: clear(0xffffff15),
            control_pressed: clear(0xffffff08),
            control_disabled: clear(0xffffff0b),
            control_border: clear(0xffffff12),
            control_edge: clear(0xffffff12),
            field: clear(0xffffff0f),
            field_focused: clear(0x1e1e1eb3),
            field_edge: clear(0xffffff8b),
            subtle_hover: clear(0xffffff0f),
            subtle_pressed: clear(0xffffff0a),
            divider: clear(0xffffff15),
            window: window(0x202020),
            layer: clear(0x3a3a3a4c),
            layer_border: clear(0x00000019),
            card: clear(0xffffff0d),
            card_border: clear(0x00000019),
            flyout: hex(0x2c2c2c),
            critical: hex(0xff99a4),
            critical_background: hex(0x442726),
            caution: hex(0xfce100),
            caution_background: hex(0x433519),
            success: hex(0x6ccb5f),
            success_background: hex(0x393d1b),
            info_background: clear(0xffffff08),
            focus_outer: hex(0xffffff),
            focus_inner: clear(0x000000b3),
        },
        (Platform::Windows, false) => Colors {
            text: clear(0x000000e4),
            text_secondary: clear(0x0000009e),
            text_tertiary: clear(0x00000072),
            text_disabled: clear(0x0000005c),
            accent: accent.dark,
            accent_hover: faded(accent.dark, 0.9),
            accent_pressed: faded(accent.dark, 0.8),
            on_accent: hex(0xffffff),
            accent_text: accent.darker,
            control: clear(0xffffffb3),
            control_hover: clear(0xf9f9f980),
            control_pressed: clear(0xf9f9f94d),
            control_disabled: clear(0xf9f9f94d),
            control_border: clear(0x0000000f),
            control_edge: clear(0x00000029),
            field: clear(0xffffffb3),
            field_focused: hex(0xffffff),
            field_edge: clear(0x00000072),
            subtle_hover: clear(0x00000009),
            subtle_pressed: clear(0x00000006),
            divider: clear(0x0000000f),
            window: window(0xf3f3f3),
            layer: clear(0xffffff80),
            layer_border: clear(0x0000000f),
            card: clear(0xffffffb3),
            card_border: clear(0x0000000f),
            flyout: hex(0xfcfcfc),
            critical: hex(0xc42b1c),
            critical_background: hex(0xfde7e9),
            caution: hex(0x9d5d00),
            caution_background: hex(0xfff4ce),
            success: hex(0x0f7b0f),
            success_background: hex(0xdff6dd),
            info_background: clear(0xf6f6f680),
            focus_outer: clear(0x000000e4),
            focus_inner: clear(0xffffffb3),
        },
        (Platform::MacOs, true) => Colors {
            text: clear(0xffffffd9),
            text_secondary: clear(0xffffff8c),
            text_tertiary: clear(0xffffff59),
            text_disabled: clear(0xffffff40),
            accent: accent.light,
            accent_hover: faded(accent.light, 0.92),
            accent_pressed: faded(accent.light, 0.8),
            on_accent: hex(0xffffff),
            accent_text: accent.lighter,
            control: clear(0xffffff1f),
            control_hover: clear(0xffffff2b),
            control_pressed: clear(0xffffff38),
            control_disabled: clear(0xffffff0f),
            control_border: clear(0xffffff12),
            control_edge: clear(0xffffff12),
            field: clear(0xffffff12),
            field_focused: clear(0xffffff14),
            field_edge: clear(0xffffff1f),
            subtle_hover: clear(0xffffff0f),
            subtle_pressed: clear(0xffffff1a),
            divider: clear(0xffffff1a),
            window: window(0x232323),
            layer: clear(0x1e1e1ecc),
            layer_border: clear(0xffffff14),
            card: clear(0xffffff0d),
            card_border: clear(0xffffff12),
            flyout: hex(0x2d2d2d),
            critical: hex(0xff6961),
            critical_background: clear(0xff453a26),
            caution: hex(0xffd426),
            caution_background: clear(0xffd60a1f),
            success: hex(0x30db5b),
            success_background: clear(0x30d15826),
            info_background: clear(0xffffff0d),
            focus_outer: faded(accent.light, 0.6),
            focus_inner: clear(0),
        },
        (Platform::MacOs, false) => Colors {
            text: clear(0x000000d9),
            text_secondary: clear(0x00000080),
            text_tertiary: clear(0x00000059),
            text_disabled: clear(0x00000040),
            accent: accent.base,
            accent_hover: faded(accent.base, 0.92),
            accent_pressed: accent.darker,
            on_accent: hex(0xffffff),
            accent_text: accent.darker,
            control: clear(0x00000014),
            control_hover: clear(0x0000001c),
            control_pressed: clear(0x00000029),
            control_disabled: clear(0x0000000a),
            control_border: clear(0x00000008),
            control_edge: clear(0x00000008),
            field: hex(0xffffff),
            field_focused: hex(0xffffff),
            field_edge: clear(0x00000021),
            subtle_hover: clear(0x0000000a),
            subtle_pressed: clear(0x00000014),
            divider: clear(0x00000014),
            window: window(0xececec),
            layer: clear(0xffffffcc),
            layer_border: clear(0x00000014),
            card: clear(0xffffffb3),
            card_border: clear(0x00000012),
            flyout: hex(0xf6f6f6),
            critical: hex(0xd70015),
            critical_background: clear(0xff3b301f),
            caution: hex(0xb25000),
            caution_background: clear(0xffcc0033),
            success: hex(0x248a3d),
            success_background: clear(0x34c75929),
            info_background: clear(0x0000000a),
            focus_outer: faded(accent.base, 0.5),
            focus_inner: clear(0),
        },
        // Values from libadwaita.
        (Platform::Gnome, true) => Colors {
            text: hex(0xffffff),
            text_secondary: clear(0xffffffb3),
            text_tertiary: clear(0xffffff8c),
            text_disabled: clear(0xffffff59),
            accent: accent.base,
            accent_hover: hex(0x4990e7),
            accent_pressed: hex(0x2d70c1),
            on_accent: hex(0xffffff),
            accent_text: accent.lighter,
            control: clear(0xffffff1a),
            control_hover: clear(0xffffff26),
            control_pressed: clear(0xffffff4d),
            control_disabled: clear(0xffffff0d),
            control_border: clear(0),
            control_edge: clear(0),
            field: clear(0xffffff1a),
            field_focused: clear(0xffffff1a),
            field_edge: clear(0),
            subtle_hover: clear(0xffffff12),
            subtle_pressed: clear(0xffffff29),
            divider: clear(0xffffff1f),
            window: window(0x2e2e32),
            layer: hex(0x222226),
            layer_border: clear(0x0000005c),
            card: clear(0xffffff14),
            card_border: clear(0x0000005c),
            flyout: hex(0x36363a),
            critical: hex(0xff938c),
            critical_background: clear(0xc01c2840),
            caution: hex(0xffc252),
            caution_background: clear(0xcd930940),
            success: hex(0x78e9ab),
            success_background: clear(0x26a26940),
            info_background: clear(0xffffff14),
            focus_outer: faded(accent.lighter, 0.5),
            focus_inner: clear(0),
        },
        (Platform::Gnome, false) => Colors {
            text: clear(0x000006cc),
            text_secondary: clear(0x0000068c),
            text_tertiary: clear(0x00000673),
            text_disabled: clear(0x00000647),
            accent: accent.base,
            accent_hover: hex(0x4990e7),
            accent_pressed: hex(0x2d70c1),
            on_accent: hex(0xffffff),
            accent_text: accent.darker,
            control: clear(0x00000614),
            control_hover: clear(0x0000061f),
            control_pressed: clear(0x0000063d),
            control_disabled: clear(0x0000060a),
            control_border: clear(0),
            control_edge: clear(0),
            field: clear(0x00000614),
            field_focused: clear(0x00000614),
            field_edge: clear(0),
            subtle_hover: clear(0x0000060f),
            subtle_pressed: clear(0x00000624),
            divider: clear(0x0000061f),
            window: window(0xebebed),
            layer: hex(0xfafafb),
            layer_border: clear(0x00000612),
            card: hex(0xffffff),
            card_border: clear(0x00000612),
            flyout: hex(0xffffff),
            critical: hex(0xc30000),
            critical_background: clear(0xe01b2426),
            caution: hex(0x905400),
            caution_background: clear(0xe5a50a33),
            success: hex(0x007c3d),
            success_background: clear(0x2ec27e33),
            info_background: clear(0x0000060a),
            focus_outer: faded(accent.base, 0.5),
            focus_inner: clear(0),
        },
    }
}

fn metrics(platform: Platform) -> Metrics {
    match platform {
        Platform::Windows => Metrics {
            control_height: px(32.),
            control_radius: px(4.),
            button_radius: px(4.),
            card_radius: px(8.),
            nav_height: px(36.),
            nav_width: px(240.),
            title_bar_height: px(40.),
            caption: px(12.),
            body: px(14.),
            subtitle: px(20.),
            title: px(28.),
            display: px(40.),
        },
        Platform::MacOs => Metrics {
            control_height: px(30.),
            control_radius: px(8.),
            button_radius: px(15.),
            card_radius: px(14.),
            nav_height: px(32.),
            nav_width: px(220.),
            title_bar_height: px(40.),
            caption: px(11.),
            body: px(13.),
            subtitle: px(17.),
            title: px(26.),
            display: px(36.),
        },
        Platform::Gnome => Metrics {
            control_height: px(36.),
            control_radius: px(9.),
            button_radius: px(9.),
            card_radius: px(12.),
            nav_height: px(38.),
            nav_width: px(240.),
            title_bar_height: px(46.),
            caption: px(12.),
            body: px(14.5),
            subtitle: px(19.),
            title: px(27.),
            display: px(38.),
        },
    }
}

/// The type ramp. Sizes, weights and fonts that belong together.
pub trait StyledText: Styled + Sized {
    fn text_caption(self, style: &Style) -> Self {
        self.text_size(style.metrics.caption).line_height(px(16.)).text_color(style.colors.text_secondary)
    }

    fn text_body(self, style: &Style) -> Self {
        self.text_size(style.metrics.body).line_height(px(20.)).text_color(style.colors.text)
    }

    fn text_strong(self, style: &Style) -> Self {
        self.text_body(style).font_weight(FontWeight::SEMIBOLD)
    }

    fn text_subtitle(self, style: &Style) -> Self {
        self.heading(style, style.metrics.subtitle)
    }

    fn text_title(self, style: &Style) -> Self {
        self.heading(style, style.metrics.title)
    }

    fn text_display(self, style: &Style) -> Self {
        self.heading(style, style.metrics.display)
    }

    fn heading(self, style: &Style, size: Pixels) -> Self {
        self.font_family(style.display_font.clone())
            .text_size(size)
            .line_height(size * 1.3)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(style.colors.text)
    }
}

impl<T: Styled + Sized> StyledText for T {}
