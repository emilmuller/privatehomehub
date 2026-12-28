use std::{
    borrow::{Borrow, Cow},
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};

use gpui_kit::base::Theme as BaseTheme;
use gpui_kit::component::{Theme, highlighter::HighlightTheme};
use gpui_kit::{
    App, Context, FontWeight, Global, Hsla, Pixels, SharedString, Styled, Subscription, TextSystem, Window,
    WindowAppearance, font, px,
};
use hub_icons::Look;
use serde::{Deserialize, Serialize};

use crate::{
    app_icon::IconStyle,
    code_colors::code_colors,
    colors::Colors,
    outside::{Place, Sky, Weather},
    scroll::bars,
    system::{self, Accent, AccentColor, System},
    window_glass::{self, Transparency, wants_through},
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

/// The font of what people read ([`StyledText::text_reading`]). Which one somebody reads fastest differs from person to
/// person, so everybody chooses for themselves.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingFont {
    /// Any font of this computer. Nothing for the one of the app.
    pub name: Option<SharedString>,
    /// Also for names, buttons and everything else, for people who read all text easier in it.
    pub everywhere: bool,
}

impl Global for ReadingFont {}

impl ReadingFont {
    /// The app brings these along, each with what it is good for.
    pub const OWN: [(&'static str, &'static str); 2] =
        [("Atkinson Hyperlegible Next", "Clear letter shapes"), ("Literata", "Made for long texts")];

    /// The other fonts on this computer that have letters, by name. Takes a while, so it does not belong on the main thread.
    pub fn installed(system: &TextSystem) -> Vec<SharedString> {
        let has_letters = |name: &str| {
            let font = font(name.to_owned());
            let id = system.resolve_font(&font);
            // Another one stands in for a font that cannot be opened.
            let is_itself = system.get_font_for_id(id).is_some_and(|found| found.family == font.family);
            let shape = |letter| system.typographic_bounds(id, px(16.), letter).ok();
            // Fonts of signs show the same empty box for every letter they do not have.
            is_itself
                && ['a', 'g'].iter().all(|letter| shape(*letter).is_some_and(|it| Some(it) != shape('\u{10ffff}')))
        };
        let names = system.all_font_names().into_iter();
        // The system hides its own with a dot, and turns those with an @ on their side.
        names
            .filter(|name| !name.starts_with(['.', '@']) && Self::OWN.iter().all(|(own, _)| own != name))
            .filter(|name| has_letters(name))
            .map(SharedString::from)
            .collect()
    }
}

/// As the bits of an f32, because a size is needed in places that know neither the app nor its style.
static TEXT_SCALE: AtomicU32 = AtomicU32::new(1_f32.to_bits());

/// The size of something that has to grow with the letters beside it, such as an icon in a line. Letters themselves have
/// the sizes of the type ramp ([`StyledText`]).
pub fn pt(size: f32) -> Pixels {
    grown(size, f32::from_bits(TEXT_SCALE.load(Relaxed)))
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
    /// How many times larger text is than usual, for what has sizes of its own, such as an email that somebody designed.
    pub text: f32,
    pub control_height: Pixels,
    /// The same on a toolbar, where things float on a ground of their own.
    pub tool_height: Pixels,
    pub control_radius: Pixels,
    pub card_radius: Pixels,
    /// One line of a list.
    pub row_height: Pixels,
    pub title_bar_height: Pixels,

    pub fine: Letters,
    pub caption: Letters,
    pub body: Letters,
    pub reading: Letters,
    pub subtitle: Letters,
    /// For what is read letter by letter, such as a command.
    pub code: Letters,
    pub title: Pixels,
    pub display: Pixels,

    /// How wide a column of [`reading`](Self::reading) gets, about 70 letters. In longer lines the eyes lose the beginning
    /// of the next one.
    pub measure: Pixels,
}

/// Keeps a window in the style of the app, see [`Style::follow_system`].
pub type Follows = [Subscription; 11];

/// How large letters are, and how high a line of them is. The two belong together: neither changes alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Letters {
    pub size: Pixels,
    pub line: Pixels,
}

impl Letters {
    /// For text that is so many times larger. A line stays as many times higher than its letters.
    fn of(size: f32, line: f32, text: f32) -> Self {
        let letters = grown(size, text);
        Self { size: letters, line: (letters * (line / size)).round() }
    }

    /// The same so many times larger, for a font that needs that to look as large, see [`Style::matched`], and for what is
    /// painted larger as a whole.
    pub(crate) fn times(self, larger: f32) -> Self {
        let size = px((self.size.as_f32() * larger * 2.).round() / 2.);
        Self { size, line: (size * (self.line / self.size)).round() }
    }
}

impl Metrics {
    /// The sizes of a Mac on every system, with text that is so many times larger.
    ///
    /// `docs/reading.md` says where the sizes of letters come from.
    fn of(text: f32) -> Self {
        let [caption, body, reading] =
            [[12., 16.], [14., 20.], [16., 24.]].map(|[size, line]| Letters::of(size, line, text));
        Self {
            text,
            control_height: grown(30., text),
            tool_height: grown(36., text),
            control_radius: px(8.),
            card_radius: px(14.),
            row_height: grown(32., text),
            title_bar_height: px(16.) + grown(36., text),
            fine: Letters::of(12., 16., text),
            caption,
            body,
            reading,
            subtitle: Letters::of(16., 22., text),
            code: Letters::of(13., 20., text),
            title: grown(23., text),
            display: grown(48., text),
            measure: (reading.size * 34.).round(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub platform: Platform,
    pub dark: bool,
    /// Whether a picture is behind all of it, see [`over_photo`](crate::over_photo).
    pub on_photo: bool,
    /// Whether this is on a pane of glass. Nothing there is glass itself.
    pub on_glass: bool,
    /// How much comes through windows, if anything does.
    pub(crate) through: Option<Transparency>,
    pub colors: Colors,
    /// What the icon of every part of the app looks like, see [`IconStyle`].
    pub app_icons: Look,
    pub metrics: Metrics,
    pub text_font: SharedString,
    /// The one that the app starts with, also when somebody has chosen another one for all text.
    pub own_font: SharedString,
    /// What Windows draws the buttons of a window with.
    pub(crate) window_font: Option<SharedString>,
    pub display_font: SharedString,
    /// What people write is in this one, see [`ReadingFont`].
    pub reading_font: SharedString,
    /// How many times larger its letters are than those of the app, so that they look as large, see [`Style::matched`].
    reading_scale: f32,
    pub mono_font: SharedString,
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

/// Inter as it is drawn for large sizes.
const DISPLAY_FONTS: [&[u8]; 4] = [
    include_bytes!("../fonts/InterDisplay-Light.ttf"),
    include_bytes!("../fonts/InterDisplay-Regular.ttf"),
    include_bytes!("../fonts/InterDisplay-SemiBold.ttf"),
    include_bytes!("../fonts/InterDisplay-Bold.ttf"),
];

/// Inter, and those of [`ReadingFont::OWN`]. Also for whoever draws text without the framework.
pub const TEXT_FONTS: [&[u8]; 13] = [
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../fonts/Inter-Bold.ttf"),
    include_bytes!("../fonts/Inter-Italic.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-Regular.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-Italic.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-SemiBold.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-Bold.ttf"),
    include_bytes!("../fonts/Literata-Regular.ttf"),
    include_bytes!("../fonts/Literata-Italic.ttf"),
    include_bytes!("../fonts/Literata-SemiBold.ttf"),
    include_bytes!("../fonts/Literata-Bold.ttf"),
];

/// A regular and a strong font, for whoever draws letters into a picture.
pub fn font_for_pictures() -> (&'static [u8], &'static [u8]) {
    (TEXT_FONTS[1], TEXT_FONTS[2])
}

/// For words in drawings, which know neither the fonts above nor more than two of their own.
pub(crate) fn drawn_font(is_strong: bool) -> &'static [u8] {
    TEXT_FONTS[if is_strong { 2 } else { 0 }]
}

pub(crate) fn init(cx: &mut App) {
    let fonts = TEXT_FONTS.into_iter().chain(DISPLAY_FONTS).map(Cow::Borrowed).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        tracing::error!(%error, "the fonts of the app could not be loaded");
    }
    cx.set_global(Appearance::default());
    cx.set_global(TextSize::default());
    cx.set_global(ReadingFont::default());
    cx.set_global(Outside::default());
    cx.set_global(Night::default());
    cx.set_global(Transparency::default());
    cx.set_global(AccentColor::default());
    cx.set_global(IconStyle::default());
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
    pub fn follow_system<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Follows {
        let again = |_: &mut V, window: &mut Window, cx: &mut Context<V>| {
            apply(window.appearance(), cx);
            window_glass::fit(window, cx);
        };
        apply(window.appearance(), cx);
        window_glass::fit(window, cx);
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
            cx.observe_global_in::<ReadingFont>(window, again),
            cx.observe_global_in::<Outside>(window, again),
            cx.observe_global_in::<System>(window, again),
            cx.observe_global_in::<Transparency>(window, again),
            cx.observe_global_in::<AccentColor>(window, again),
            cx.observe_global_in::<IconStyle>(window, again),
            // Its glass depends on the screen that it is on.
            cx.observe_window_bounds(window, |_, window, cx| window_glass::fit(window, cx)),
        ]
    }

    pub(crate) fn new(
        platform: Platform,
        dark: bool,
        accent: Accent,
        through: Option<Transparency>,
        fonts: &[String],
    ) -> Self {
        let installed = |names: &[&'static str]| names.iter().copied().find(|name| fonts.iter().any(|f| f == name));
        // A Mac has a font of its own, and only a Mac may have it. Inter was drawn after the same model.
        let is_mac = platform == Platform::MacOs;
        let own = |names: &[&'static str]| installed(names).filter(|_| is_mac);
        let text_font = SharedString::from(own(&["SF Pro Text", ".AppleSystemUIFont"]).unwrap_or("Inter"));
        // The same letters, drawn for large sizes.
        let display_font =
            SharedString::from(own(&["SF Pro Display", ".AppleSystemUIFont"]).unwrap_or("Inter Display"));
        let mono = ["Cascadia Mono", "SF Mono", "Adwaita Mono", "Consolas", "Menlo", "DejaVu Sans Mono"];
        Self {
            platform,
            dark,
            on_photo: false,
            on_glass: false,
            through,
            colors: Colors::new(platform, dark, accent, through),
            app_icons: Look::Default,
            metrics: Metrics::of(1.),
            reading_font: text_font.clone(),
            reading_scale: 1.,
            own_font: text_font.clone(),
            window_font: (platform == Platform::Windows)
                .then(|| installed(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]))
                .flatten()
                .map(SharedString::from),
            text_font,
            display_font,
            mono_font: installed(&mono).unwrap_or(".SystemUIFont").into(),
        }
    }
}

/// The most that letters are made larger to look as large as those of the app.
const MOST_LARGER: f32 = 1.25;

/// How high the small letters of a font are at this size.
pub fn small_letters(name: &SharedString, size: Pixels, cx: &App) -> Pixels {
    let system = cx.text_system();
    system.x_height(system.resolve_font(&font(name.clone())), size)
}

impl Style {
    /// The same style with text that is so many times larger.
    fn with_text(self, scale: f32) -> Self {
        Self { metrics: Metrics::of(scale), ..self }
    }

    /// The same style with another font for reading, if this computer has it.
    fn with_reading(self, font: &ReadingFont, fonts: &[String]) -> Self {
        let Some(name) = font.name.as_ref().filter(|name| fonts.iter().any(|font| font == name.as_ref())) else {
            return self;
        };
        match font.everywhere {
            true => Self { reading_font: name.clone(), text_font: name.clone(), display_font: name.clone(), ..self },
            false => Self { reading_font: name.clone(), ..self },
        }
    }

    /// The same style with letters of the chosen font that look as large as those of the app do.
    ///
    /// At the same size, one font draws an x much higher than another, and that is what people read by. `docs/reading.md`
    /// has more about it. `small` is how high the small letters of a font are.
    fn matched(self, small: impl Fn(&SharedString) -> f32) -> Self {
        let (own, chosen) = (small(&self.own_font), small(&self.reading_font));
        // Some fonts don't say it, or something that can't be right.
        let scale = if own > 0. && chosen > 0. { (own / chosen).clamp(1., MOST_LARGER) } else { 1. };
        let Metrics { fine, caption, body, reading, subtitle, .. } = self.metrics;
        let everywhere = if self.text_font == self.reading_font { scale } else { 1. };
        let metrics = Metrics {
            fine: fine.times(everywhere),
            caption: caption.times(everywhere),
            body: body.times(everywhere),
            subtitle: subtitle.times(everywhere),
            reading: reading.times(scale),
            ..self.metrics
        };
        Self { reading_scale: scale / everywhere, metrics, ..self }
    }

    /// How text to read looks in this font, for whoever has not chosen it yet.
    pub fn reading_in(&self, font: &SharedString, cx: &App) -> Letters {
        let style = Self {
            reading_font: font.clone(),
            text_font: self.own_font.clone(),
            metrics: Metrics::of(self.metrics.text),
            ..self.clone()
        };
        style.matched(|name| small_letters(name, px(16.), cx).into()).metrics.reading
    }

    /// How large letters have to be in the reading font, to look as large as these do in the font of the app.
    pub fn for_reading(&self, letters: Letters) -> Letters {
        letters.times(self.reading_scale)
    }

    /// The same style when it is dark.
    pub(crate) fn by_night(&self, cx: &App) -> Self {
        self.when(true, cx)
    }

    fn when(&self, dark: bool, cx: &App) -> Self {
        let colors = Colors::new(self.platform, dark, AccentColor::now(cx), self.through);
        Self { dark, colors, ..self.clone() }
    }
}

/// Whether the app shows the earth in space right now, which is dark.
#[derive(Default)]
struct Night(bool);

impl Global for Night {}

/// Makes the whole app dark for as long as it shows the earth in space, whatever people chose.
pub fn set_night(is_night: bool, cx: &mut App) {
    if cx.global::<Night>().0 != is_night {
        cx.set_global(Night(is_night));
        every_window(cx);
    }
}

/// The style that people chose, if the app is dark for another reason right now, see [`set_night`]. For whatever is not on
/// the way to the earth, such as what stays on the desktop.
pub(crate) fn beside_night(cx: &App) -> Option<Arc<Style>> {
    let is_other = cx.global::<Night>().0 && !wants_dark(cx.window_appearance(), cx);
    is_other.then(|| Arc::new(own(cx).when(false, cx)))
}

/// Whether the app is dark because of what people chose here or in the system.
fn wants_dark(system: WindowAppearance, cx: &App) -> bool {
    let wanted = match std::env::var("HUB_THEME").as_deref() {
        Ok("dark") => Appearance::Dark,
        Ok("light") => Appearance::Light,
        _ => *cx.global::<Appearance>(),
    };
    let is_dark = matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark);
    match wanted {
        Appearance::Dark => true,
        Appearance::Light => false,
        Appearance::System => is_dark,
        Appearance::Sky => is_dark || Sky::at(&jiff::ZonedDateTime::now(), Outside::get(cx).place).is_dark(),
    }
}

fn apply(system: WindowAppearance, cx: &mut App) {
    cx.set_reduce_motion(!system::wants_motion());
    let dark = cx.global::<Night>().0 || wants_dark(system, cx);
    let accent = AccentColor::now(cx);
    let scale = cx.global::<TextSize>().scale(cx);
    TEXT_SCALE.store(scale.to_bits(), Relaxed);
    let fonts = cx.text_system().all_font_names();
    let mut style = Style::new(Platform::current(), dark, accent, wants_through(cx), &fonts)
        .with_text(scale)
        .with_reading(cx.global::<ReadingFont>(), &fonts)
        .matched(|name| small_letters(name, px(16.), cx).into());
    style.app_icons = cx.global::<IconStyle>().look(style.colors.accent);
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
        theme.font_size = style.metrics.body.size;
        theme.radius = style.metrics.control_radius;
        theme.radius_lg = style.metrics.card_radius;
        theme.focus_ring = false;
        theme.colors.foreground = colors.text;
        theme.colors.muted_foreground = colors.text_tertiary;
        theme.colors.background = colors.window;
        theme.colors.caret = colors.accent_text;
        theme.colors.selection = colors.selected_text;
        (theme.colors.link, theme.colors.link_hover) = (colors.accent_text, colors.accent_text);
        theme.colors.border = colors.flyout_border;
        theme.colors.popover = colors.flyout;
        theme.colors.popover_foreground = colors.text;
        theme.colors.accent = colors.subtle_hover;
        theme.colors.accent_foreground = colors.text;
        theme.colors.switch = colors.text_disabled;
        theme.colors.overlay = Hsla { a: if style.dark { 0.55 } else { 0.3 }, ..gpui_kit::black() };
        theme.colors.primary = colors.accent_ground;
        theme.colors.primary_foreground = colors.on_accent;
        theme.colors.table = gpui_kit::transparent_black();
        theme.colors.table_head = gpui_kit::transparent_black();
        theme.colors.table_head_foreground = colors.text_secondary;
        theme.colors.table_hover = colors.subtle_hover;
        theme.colors.table_active = colors.selected;
        theme.colors.table_active_border = colors.accent;
        theme.colors.table_row_border = colors.divider;
        // The colors of changed lines.
        theme.colors.success = colors.added_line;
        theme.colors.danger = colors.removed_line;
    });
    BaseTheme::global_mut(cx).scrollbar = bars(&style.colors);
    cx.set_global(ActiveStyleGlobal(Arc::new(style), RefCell::default()));
    cx.refresh_windows();
}

/// The type ramp. Sizes, weights and fonts that belong together. Pages use these names and no sizes of their own, which
/// `cargo test -p hub-wording` checks. `docs/reading.md` says why they are what they are.
pub trait StyledText: Styled + Sized {
    /// Letters of a size, in lines that are as high as they should be for it.
    fn letters(self, letters: Letters) -> Self {
        self.text_size(letters.size).line_height(letters.line)
    }

    /// The smallest there is, for a number or a word that has little room, such as a badge or an event of a busy week.
    /// Nothing that people have to read to understand something.
    fn text_fine(self, style: &Style) -> Self {
        self.letters(style.metrics.fine)
    }

    /// For what goes with something else and is taken in at a glance, such as a time or a size.
    fn text_caption(self, style: &Style) -> Self {
        self.letters(style.metrics.caption).text_color(style.colors.text_secondary)
    }

    /// For names, buttons and everything else on a page.
    fn text_body(self, style: &Style) -> Self {
        self.letters(style.metrics.body).text_color(style.colors.text)
    }

    /// For a sentence that explains something, such as what a setting does. As large as everything else, because it is
    /// there to be read.
    fn text_note(self, style: &Style) -> Self {
        self.letters(style.metrics.body).text_color(style.colors.text_secondary)
    }

    /// For what people read from beginning to end: messages, emails, answers, posts, pages of the wiki and documents. Also
    /// for the fields where they write them. Goes into a column that is no wider than [`Metrics::measure`].
    fn text_reading(self, style: &Style) -> Self {
        self.font_family(style.reading_font.clone()).letters(style.metrics.reading).text_color(style.colors.text)
    }

    /// What a field is called, above it.
    fn text_label(self, style: &Style) -> Self {
        self.text_body(style).font_weight(FontWeight::MEDIUM)
    }

    /// For commands, code and everything else in which every letter counts.
    fn text_code(self, style: &Style) -> Self {
        self.font_family(style.mono_font.clone()).letters(style.metrics.code)
    }

    /// For emoji that stand alone. Other fonts have some of them too, but only in black.
    fn text_emoji(self, size: Pixels) -> Self {
        self.text_as_large_as(size).font_family(if cfg!(windows) {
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
        self.text_strong(style).letters(style.metrics.subtitle)
    }

    fn text_title(self, style: &Style) -> Self {
        self.heading(style, style.metrics.title)
    }

    fn text_display(self, style: &Style) -> Self {
        self.heading(style, style.metrics.display)
    }

    /// Letters as a sign, such as the first ones of a name: in the middle of something, and that part of its height.
    fn text_as_sign(self, part: f32, whole: Pixels) -> Self {
        self.text_size(whole * part).line_height(whole)
    }

    /// Another size than usual, for a headline or a large number. With a line as high as the fonts of all systems are. In a
    /// lower one the end of a g is missing where something is cut to fit.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `docs/reading.md` says why.
    #[test]
    fn text_is_large_enough_with_room_between_the_lines() {
        for text in [1., 1.15, 1.3, 1.5] {
            let all = Metrics::of(text);
            for Letters { size, line } in [all.fine, all.caption, all.body, all.reading, all.subtitle, all.code] {
                assert!(size >= px(12.) && line >= size * 1.3, "at {text}: {size} in {line}");
            }
            assert!(all.reading.size > all.body.size && all.body.size > all.caption.size);
            assert!(all.reading.line >= all.reading.size * 1.45, "at {text}");
        }
    }

    #[test]
    fn a_font_that_is_not_there_changes_nothing() {
        let fonts = ["Literata".to_owned()];
        let accent = || Accent::from_one(gpui_kit::rgb(0x0067c0).into());
        let system = || Style::new(Platform::Windows, false, accent(), None, &fonts);
        let chosen = |name: &str, everywhere| ReadingFont { name: Some(name.to_owned().into()), everywhere };
        assert_eq!(system().with_reading(&chosen("Papyrus", true), &fonts), system());
        let read = system().with_reading(&chosen("Literata", false), &fonts);
        assert_eq!((read.reading_font.as_ref(), &read.text_font), ("Literata", &system().text_font));
        assert_eq!(system().with_reading(&chosen("Literata", true), &fonts).text_font.as_ref(), "Literata");
    }

    #[test]
    fn every_font_looks_as_large_as_the_one_of_the_app() {
        let fonts = ["Literata".to_owned()];
        let accent = Accent::from_one(gpui_kit::rgb(0x0067c0).into());
        let system = Style::new(Platform::Windows, false, accent, None, &fonts);
        let small = |lower: f32| move |name: &SharedString| if name == "Literata" { lower } else { 8.8 };
        let chosen = |everywhere| ReadingFont { name: Some("Literata".into()), everywhere };
        let usual = system.metrics.clone();

        let read = system.clone().with_reading(&chosen(false), &fonts).matched(small(8.));
        assert_eq!((read.metrics.reading.size, read.metrics.body), (px(17.5), usual.body));
        assert_eq!(read.for_reading(usual.body).size, px(15.5));
        assert_eq!(read.metrics.measure, usual.measure);
        // With the font everywhere, everything is larger and nothing twice.
        let all = system.clone().with_reading(&chosen(true), &fonts).matched(small(8.));
        assert_eq!((all.metrics.body.size, all.for_reading(all.metrics.body)), (px(15.5), all.metrics.body));
        // Neither the font of the app nor one that says nothing changes the sizes.
        assert_eq!(system.clone().matched(small(8.)).metrics, usual);
        assert_eq!(system.with_reading(&chosen(false), &fonts).matched(small(0.)).metrics, usual);
    }
}
