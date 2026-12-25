use std::{
    borrow::{Borrow, Cow},
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};

use gpui_kit::component::{Theme, highlighter::HighlightTheme};
use gpui_kit::{
    App, Background, ColorSpace, Context, FontWeight, Global, Hsla, Pixels, SharedString, Styled, Subscription, Window,
    WindowAppearance, linear_color_stop, linear_gradient, px,
};
use hub_icons::Lead;
use hub_themes::{Scene, Theme as Look, Tones};
use serde::{Deserialize, Serialize};

use crate::{
    code_colors::code_colors,
    colors::Colors,
    motion::blend,
    outside::{Place, Sky, Weather},
    system::{self, Accent, System},
};

/// The system the app is at home on. Decides about greys, fonts, sizes, corners and window buttons.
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
    /// Like everything else on this computer.
    #[default]
    System,
    /// Light by day, and dark once the sun is down where the home is. A system that is set to dark stays dark.
    Sky,
    Light,
    Dark,
}

impl Global for Appearance {}

/// How large text is, in percent of the usual. Everything that holds text grows with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TextSize(Option<u16>);

impl Global for TextSize {}

impl TextSize {
    /// As large as everywhere else on this computer.
    pub const SYSTEM: Self = Self(None);
    /// Larger text no longer fits next to other things.
    const MOST: f32 = 1.5;

    pub fn percent(percent: u16) -> Self {
        Self(Some(percent))
    }

    fn scale(self, cx: &App) -> f32 {
        let wanted = self.0.map_or(cx.global::<System>().text, |percent| f32::from(percent) / 100.);
        wanted.clamp(1., Self::MOST)
    }
}

/// As the bits of an f32, because a size is needed in places that know neither the app nor its style.
static TEXT_SCALE: AtomicU32 = AtomicU32::new(1_f32.to_bits());

/// The size of letters, or the height of a line of them, for whoever wants larger text. Everything that is not in the type
/// ramp ([`StyledText`]) goes through this.
pub fn pt(size: f32) -> Pixels {
    grown(size, f32::from_bits(TEXT_SCALE.load(Relaxed)))
}

/// How much larger than usual text is, for what is measured in the size of its letters.
pub fn text_scale() -> f32 {
    f32::from_bits(TEXT_SCALE.load(Relaxed))
}

/// How high something with text in it is, such as a row. The room around its text does not grow.
pub fn high(size: f32) -> Pixels {
    around_text(size, 0.75)
}

/// How wide something with text in it is, such as the list beside a page. It grows less than its text does, because the
/// window is as wide as before.
pub fn wide(size: f32) -> Pixels {
    around_text(size, 0.5)
}

fn around_text(size: f32, part: f32) -> Pixels {
    let scale = f32::from_bits(TEXT_SCALE.load(Relaxed));
    px((size * (1. + (scale - 1.) * part)).round())
}

/// What is large already grows less, because everybody can read it.
fn grown(size: f32, scale: f32) -> Pixels {
    let part = 1. - ((size - 16.) / 32.).clamp(0., 0.5);
    px((size * (1. + (scale - 1.) * part) * 2.).round() / 2.)
}

/// The theme that the app wears.
pub(crate) struct Worn(&'static Look);

impl Global for Worn {}

/// Gives the whole app another theme, in every window at once.
pub fn wear(theme: &'static Look, cx: &mut App) {
    if cx.global::<Worn>().0 != theme {
        cx.set_global(Worn(theme));
        every_window(cx);
    }
}

/// The theme that the app wears right now.
pub fn worn(cx: &App) -> &'static Look {
    cx.global::<Worn>().0
}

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

/// What there is to know about the sky over the home, as far as the app knows where that is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outlook {
    /// How it is outside, such as `−3°, snow`.
    pub weather: Option<String>,
    /// Something in the sky worth a look tonight.
    pub notable: Option<&'static str>,
    /// When the sun sets or rises next.
    pub sun: Option<String>,
}

pub fn outlook(cx: &App) -> Outlook {
    let Outside { place, weather } = Outside::get(cx);
    let now = jiff::ZonedDateTime::now();
    Outlook {
        weather: weather.map(Weather::words),
        notable: Sky::at(&now, place).has_full_moon().then_some("Full moon tonight"),
        sun: place.map(|place| Sky::sun(&now, place)),
    }
}

/// Whether there is something to see behind the sign-in and behind Home. Otherwise they are pages like all others.
pub fn has_scene(cx: &App) -> bool {
    worn(cx).scene != Scene::None
}

/// Where the home is, if the app knows.
pub fn home_place(cx: &App) -> Option<Place> {
    Outside::get(cx).place
}

/// Tells the sky where to be. Without this it goes by the time zone.
pub fn set_place(place: Option<Place>, cx: &mut App) {
    set_outside(Outside { place, ..Outside::get(cx) }, cx);
}

/// Tells what the weather is over the home.
pub fn set_weather(weather: Option<Weather>, cx: &mut App) {
    set_outside(Outside { weather, ..Outside::get(cx) }, cx);
}

/// Everything that is painted again costs something, so only when there is a difference.
fn set_outside(outside: Outside, cx: &mut App) {
    if outside != Outside::get(cx) {
        cx.set_global(outside);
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
    pub title_bar_height: Pixels,

    pub caption: Pixels,
    pub body: Pixels,
    pub subtitle: Pixels,
    pub title: Pixels,
    pub display: Pixels,
}

impl Metrics {
    /// As large and as round as the controls of the system, with text that is so many times larger.
    fn of(platform: Platform, text: f32) -> Self {
        let [control, radius, card, row, body, title] = match platform {
            Platform::Windows => [32., 4., 8., 34., 14., 24.],
            Platform::MacOs => [28., 6., 10., 30., 13., 22.],
            Platform::Gnome => [34., 8., 12., 36., 14.5, 23.],
        };
        Self {
            control_height: grown(control, text),
            control_radius: px(radius),
            button_radius: px(radius),
            card_radius: px(card),
            row_height: grown(row, text),
            title_bar_height: px(46.),
            caption: grown(12., text),
            body: grown(body, text),
            subtitle: grown(body + 2., text),
            title: grown(title, text),
            display: grown(48., text),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub platform: Platform,
    pub dark: bool,
    /// Whether a picture is behind all of it, see [`over_photo`](crate::over_photo).
    pub on_photo: bool,
    pub theme: &'static Look,
    pub colors: Colors,
    /// The color that leads in painted icons.
    pub lead: Lead,
    pub metrics: Metrics,
    pub text_font: SharedString,
    pub display_font: SharedString,
    pub mono_font: SharedString,
    /// The system's own font for window buttons, when it has one.
    pub(crate) window_font: Option<SharedString>,
}

/// The style of the app, and the one that a part of a window has for itself while it is drawn.
pub(crate) struct ActiveStyleGlobal(Arc<Style>, RefCell<Option<Arc<Style>>>);

impl Global for ActiveStyleGlobal {}

pub trait ActiveStyle {
    fn style(&self) -> Arc<Style>;
}

impl ActiveStyle for App {
    fn style(&self) -> Arc<Style> {
        let ActiveStyleGlobal(style, lent) = self.global();
        lent.borrow().as_ref().unwrap_or(style).clone()
    }
}

/// The style of the app itself, also in the middle of something that is drawn with another one.
pub(crate) fn own(cx: &App) -> Arc<Style> {
    cx.global::<ActiveStyleGlobal>().0.clone()
}

/// Draws something with another style than the rest of the app.
pub(crate) fn lend<C: Borrow<App>, T>(style: &Arc<Style>, cx: &mut C, draw: impl FnOnce(&mut C) -> T) -> T {
    let before = (*cx).borrow().global::<ActiveStyleGlobal>().1.replace(Some(style.clone()));
    let drawn = draw(cx);
    (*cx).borrow().global::<ActiveStyleGlobal>().1.replace(before);
    drawn
}

/// Onest, where the system has no font of its own.
const FONTS: [&[u8]; 3] = [
    include_bytes!("../fonts/Onest-Regular.ttf"),
    include_bytes!("../fonts/Onest-Medium.ttf"),
    include_bytes!("../fonts/Onest-SemiBold.ttf"),
];

/// A regular and a strong font, for whoever draws letters into a picture.
pub fn font_for_pictures() -> (&'static [u8], &'static [u8]) {
    (FONTS[1], FONTS[2])
}

/// For words in drawings, which know neither the fonts above nor more than two of their own.
pub(crate) fn drawn_font(is_strong: bool) -> &'static [u8] {
    FONTS[if is_strong { 2 } else { 0 }]
}

pub(crate) fn init(cx: &mut App) {
    if let Err(error) = cx.text_system().add_fonts(FONTS.map(Cow::Borrowed).to_vec()) {
        tracing::error!(%error, "the fonts of the app could not be loaded");
    }
    cx.set_global(Appearance::default());
    cx.set_global(TextSize::default());
    cx.set_global(Worn(&hub_themes::themes()[0]));
    cx.set_global(Outside::default());
    cx.set_global(Night::default());
    system::init(Platform::current(), cx);
    apply(cx.window_appearance(), cx);
    // The sun goes down without telling anybody.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(BY_THE_SUN).await;
            cx.update(|cx| {
                if *cx.global::<Appearance>() == Appearance::Sky {
                    every_window(cx);
                }
            });
        }
    })
    .detach();
}

/// How often the app looks whether it is dark outside by now.
const BY_THE_SUN: Duration = Duration::from_secs(60);

/// Lets every window look again at how it should look.
fn every_window(cx: &mut App) {
    let chosen = *cx.global::<Appearance>();
    cx.set_global(chosen);
}

impl Style {
    /// Keeps a window in step with the system and with the sky. Lasts as long as what it returns.
    pub fn follow_system<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> [Subscription; 6] {
        let again = |_: &mut V, window: &mut Window, cx: &mut Context<V>| {
            apply(window.appearance(), cx);
            system::dress(cx.style().dark, window, cx);
        };
        apply(window.appearance(), cx);
        system::dress(cx.style().dark, window, cx);
        [
            cx.observe_window_appearance(window, again),
            // Some settings change without any signal, but nobody can change them without leaving the window.
            cx.observe_window_activation(window, move |this, window, cx| {
                if window.is_window_active() {
                    again(this, window, cx);
                }
            }),
            cx.observe_global_in::<Appearance>(window, again),
            cx.observe_global_in::<TextSize>(window, again),
            cx.observe_global_in::<Outside>(window, again),
            cx.observe_global_in::<System>(window, again),
        ]
    }

    pub(crate) fn new(platform: Platform, dark: bool, accent: Accent, theme: &'static Look, fonts: &[String]) -> Self {
        let installed = |names: &[&'static str]| names.iter().copied().find(|name| fonts.iter().any(|f| f == name));
        // What the rest of the desktop is written in. An app in another font looks like a page from somewhere else.
        let text = match platform {
            Platform::Windows => ["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"].as_slice(),
            Platform::MacOs => &["SF Pro Text", ".AppleSystemUIFont"],
            Platform::Gnome => &["Adwaita Sans", "Cantarell"],
        };
        // The same letters, drawn for large sizes.
        let display = match platform {
            Platform::Windows => ["Segoe UI Variable Display", "Segoe UI Variable", "Segoe UI"].as_slice(),
            Platform::MacOs => &["SF Pro Display", ".AppleSystemUIFont"],
            Platform::Gnome => &["Adwaita Sans", "Cantarell"],
        };
        let mono = ["Cascadia Mono", "SF Mono", "Adwaita Mono", "Consolas", "Menlo", "DejaVu Sans Mono"];
        Self {
            platform,
            dark,
            on_photo: false,
            colors: Colors::new(platform, dark, accent, theme.tones.as_ref()),
            lead: lead(theme.tones.as_ref()),
            theme,
            metrics: Metrics::of(platform, 1.),
            text_font: installed(text).unwrap_or("Onest").into(),
            display_font: installed(display).unwrap_or("Onest").into(),
            mono_font: installed(&mono).unwrap_or(".SystemUIFont").into(),
            window_font: (platform == Platform::Windows)
                .then(|| installed(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]))
                .flatten()
                .map(SharedString::from),
        }
    }
}

/// Painted icons go with the theme. Without one of our own they stay blue, whatever color the system has.
fn lead(tones: Option<&Tones>) -> Lead {
    tones.map(|tones| Lead::like(tones.accent.0)).unwrap_or_default()
}

impl Style {
    /// The same style with text that is so many times larger.
    fn with_text(self, scale: f32) -> Self {
        Self { metrics: Metrics::of(self.platform, scale), ..self }
    }

    /// The same style when it is dark.
    pub(crate) fn by_night(&self, cx: &App) -> Self {
        self.wearing(self.theme, true, cx)
    }

    /// The same style with another theme.
    pub(crate) fn wearing(&self, theme: &'static Look, dark: bool, cx: &App) -> Self {
        let colors = Colors::new(self.platform, dark, cx.global::<System>().accent, theme.tones.as_ref());
        Self { dark, colors, lead: lead(theme.tones.as_ref()), theme, ..self.clone() }
    }

    /// What the frame of a window is painted with, where nothing of the desktop comes through. A theme has a breath of its
    /// color in there, as if some light came from above.
    pub fn ground(&self) -> Background {
        let c = &self.colors;
        if self.theme.tones.is_none() {
            return c.window.into();
        }
        let light = blend(c.window, c.accent, if self.dark { 0.13 } else { 0.10 });
        linear_gradient(165., linear_color_stop(light, 0.), linear_color_stop(c.window, 0.75))
            .color_space(ColorSpace::Oklab)
    }
}

/// Whether the app shows the scene of the theme right now, which is dark.
#[derive(Default)]
struct Night(bool);

impl Global for Night {}

/// Makes the whole app dark for as long as it shows the scene of the theme, whatever people chose. Without a scene
/// nothing changes.
pub fn set_night(is_night: bool, cx: &mut App) {
    if cx.global::<Night>().0 != is_night {
        cx.set_global(Night(is_night));
        every_window(cx);
    }
}

fn apply(system: WindowAppearance, cx: &mut App) {
    cx.set_reduce_motion(!system::wants_motion());
    let wanted = match std::env::var("HUB_THEME").as_deref() {
        Ok("dark") => Appearance::Dark,
        Ok("light") => Appearance::Light,
        _ => *cx.global::<Appearance>(),
    };
    let is_dark = matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark);
    let dark = match wanted {
        _ if cx.global::<Night>().0 && has_scene(cx) => true,
        Appearance::Dark => true,
        Appearance::Light => false,
        Appearance::System => is_dark,
        Appearance::Sky => is_dark || Sky::at(&jiff::ZonedDateTime::now(), Outside::get(cx).place).is_dark(),
    };
    let accent = cx.global::<System>().accent;
    let scale = cx.global::<TextSize>().scale(cx);
    TEXT_SCALE.store(scale.to_bits(), Relaxed);
    let style = Style::new(Platform::current(), dark, accent, worn(cx), &cx.text_system().all_font_names());
    let style = style.with_text(scale);
    if cx.try_global::<ActiveStyleGlobal>().is_some_and(|current| *current.0 == style) {
        return;
    }

    // Text fields, menus and dialogs come from gpui-component, which has a theme of its own.
    let theme = if dark { WindowAppearance::Dark } else { WindowAppearance::Light };
    Theme::change(theme, None, cx);
    Theme::update(cx, |theme| {
        let colors = &style.colors;
        let mut highlights = HighlightTheme::clone(&code_colors(style.dark));
        highlights.style.editor_gutter_background = Some(colors.code);
        theme.highlight_theme = Arc::new(highlights);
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
        theme.colors.selection = colors.selected;
        theme.colors.border = colors.flyout_border;
        theme.colors.popover = colors.flyout;
        theme.colors.popover_foreground = colors.text;
        theme.colors.accent = colors.subtle_hover;
        theme.colors.accent_foreground = colors.text;
        theme.colors.switch = colors.text_disabled;
        theme.colors.overlay = Hsla { a: if style.dark { 0.55 } else { 0.3 }, ..gpui_kit::black() };
        theme.colors.primary = colors.accent;
        theme.colors.primary_foreground = colors.on_accent;
        // The colors of changed lines.
        theme.colors.success = colors.added_line;
        theme.colors.danger = colors.removed_line;
        theme.colors.scrollbar = gpui_kit::transparent_black();
        theme.colors.scrollbar_thumb = colors.text_disabled;
        theme.colors.scrollbar_thumb_hover = colors.text_tertiary;
    });
    cx.set_global(ActiveStyleGlobal(Arc::new(style), RefCell::default()));
    cx.refresh_windows();
}

/// The type ramp. Sizes, weights and fonts that belong together.
pub trait StyledText: Styled + Sized {
    fn text_caption(self, style: &Style) -> Self {
        self.text_size(style.metrics.caption).line_height(pt(16.)).text_color(style.colors.text_secondary)
    }

    fn text_body(self, style: &Style) -> Self {
        self.text_size(style.metrics.body).line_height(pt(20.)).text_color(style.colors.text)
    }

    /// What a field is called, above it.
    fn text_label(self, style: &Style) -> Self {
        self.text_body(style).font_weight(FontWeight::MEDIUM)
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
        self.text_strong(style).text_as_large_as(style.metrics.subtitle)
    }

    fn text_title(self, style: &Style) -> Self {
        self.heading(style, style.metrics.title)
    }

    fn text_display(self, style: &Style) -> Self {
        self.heading(style, style.metrics.display)
    }

    /// Another size than usual, with a line as high as the fonts of all systems are. In a lower one the end of a g is
    /// missing where something is cut to fit.
    fn text_as_large_as(self, size: Pixels) -> Self {
        self.text_size(size).line_height((size * 1.36).ceil())
    }

    /// Large letters, in any size. The larger, the lighter.
    fn heading(self, style: &Style, size: Pixels) -> Self {
        self.font_family(style.display_font.clone())
            .text_as_large_as(size)
            .font_weight(if size < px(30.) { FontWeight::SEMIBOLD } else { FontWeight(350.) })
            .text_color(style.colors.text)
    }
}

impl<T: Styled + Sized> StyledText for T {}
