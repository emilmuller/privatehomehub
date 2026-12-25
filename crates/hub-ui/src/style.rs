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
    App, Background, ColorSpace, Context, FontWeight, Global, Hsla, Pixels, SharedString, Styled, Subscription,
    TextSystem, Window, WindowAppearance, font, linear_color_stop, linear_gradient, px,
};
use hub_icons::Lead;
use hub_themes::{Scene, Theme as Look, Tones};
use serde::{Deserialize, Serialize};

use crate::{
    code_colors::code_colors,
    colors::Colors,
    motion::blend,
    outside::{Place, Sky, Weather},
    scroll::bars,
    system::{self, Accent, System},
    window_glass::{Transparency, seen_through},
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
    /// Any font of this computer. Nothing for the one of the system.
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
    /// How many times larger text is than usual, for what has sizes of its own, such as an email that somebody designed.
    pub text: f32,
    pub control_height: Pixels,
    pub control_radius: Pixels,
    pub button_radius: Pixels,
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
pub type Follows = [Subscription; 9];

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
}

impl Metrics {
    /// As large and as round as the controls of the system, with text that is so many times larger.
    ///
    /// `docs/reading.md` says where the sizes come from.
    fn of(platform: Platform, text: f32) -> Self {
        let [control, radius, card, row, title] = match platform {
            Platform::Windows => [32., 4., 8., 34., 25.],
            Platform::MacOs => [28., 6., 10., 30., 23.],
            Platform::Gnome => [34., 8., 12., 36., 24.],
        };
        // The points of a Mac are smaller on most of its screens, but they are also looked at from closer.
        let [caption, body, reading] = match platform {
            Platform::Windows | Platform::Gnome => [[13., 18.], [15., 21.], [17., 26.]],
            Platform::MacOs => [[12., 16.], [14., 20.], [16., 24.]],
        }
        .map(|[size, line]| Letters::of(size, line, text));
        Self {
            text,
            control_height: grown(control, text),
            control_radius: px(radius),
            button_radius: px(radius),
            card_radius: px(card),
            row_height: grown(row, text),
            title_bar_height: px(46.),
            fine: Letters::of(12., 16., text),
            caption,
            body,
            reading,
            subtitle: Letters::of(17., 24., text),
            code: Letters::of(13., 20., text),
            title: grown(title, text),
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
    pub theme: &'static Look,
    /// How much comes through windows, if anything does.
    pub(crate) through: Option<Transparency>,
    pub colors: Colors,
    /// The color that leads in painted icons.
    pub lead: Lead,
    pub metrics: Metrics,
    pub text_font: SharedString,
    /// The one that the system uses itself, also when somebody has chosen another one for all text.
    pub system_font: SharedString,
    pub display_font: SharedString,
    /// What people write is in this one, see [`ReadingFont`].
    pub reading_font: SharedString,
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

/// Those of [`ReadingFont::OWN`], also for whoever draws text without the framework.
pub const READING_FONTS: [&[u8]; 8] = [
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
    (FONTS[1], FONTS[2])
}

/// For words in drawings, which know neither the fonts above nor more than two of their own.
pub(crate) fn drawn_font(is_strong: bool) -> &'static [u8] {
    FONTS[if is_strong { 2 } else { 0 }]
}

pub(crate) fn init(cx: &mut App) {
    if let Err(error) = cx.text_system().add_fonts(FONTS.into_iter().chain(READING_FONTS).map(Cow::Borrowed).collect())
    {
        tracing::error!(%error, "the fonts of the app could not be loaded");
    }
    cx.set_global(Appearance::default());
    cx.set_global(TextSize::default());
    cx.set_global(ReadingFont::default());
    cx.set_global(Worn(&hub_themes::themes()[0]));
    cx.set_global(Outside::default());
    cx.set_global(Night::default());
    cx.set_global(Transparency::default());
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
            system::dress(cx.style().dark, window, cx);
        };
        apply(window.appearance(), cx);
        system::dress(cx.style().dark, window, cx);
        [
            cx.observe_window_appearance(window, again),
            // Some settings change without any signal, but nobody can change them without leaving the window.
            cx.observe_window_activation(window, move |this, window, cx| {
                match window.is_window_active() {
                    true => again(this, window, cx),
                    // It steps back a little.
                    false => system::dress(cx.style().dark, window, cx),
                }
            }),
            cx.observe_global_in::<Appearance>(window, again),
            cx.observe_global_in::<TextSize>(window, again),
            cx.observe_global_in::<ReadingFont>(window, again),
            cx.observe_global_in::<Outside>(window, again),
            cx.observe_global_in::<System>(window, again),
            cx.observe_global_in::<Transparency>(window, again),
            // Its corners and its glass depend on where it is and how large.
            cx.observe_window_bounds(window, |_, window, cx| system::dress(cx.style().dark, window, cx)),
        ]
    }

    pub(crate) fn new(
        platform: Platform,
        dark: bool,
        accent: Accent,
        theme: &'static Look,
        through: Option<Transparency>,
        fonts: &[String],
    ) -> Self {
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
        let text_font = SharedString::from(installed(text).unwrap_or("Onest"));
        let mono = ["Cascadia Mono", "SF Mono", "Adwaita Mono", "Consolas", "Menlo", "DejaVu Sans Mono"];
        Self {
            platform,
            dark,
            on_photo: false,
            through,
            colors: Colors::new(platform, dark, accent, theme.tones.as_ref(), through),
            lead: lead(theme.tones.as_ref()),
            theme,
            metrics: Metrics::of(platform, 1.),
            reading_font: text_font.clone(),
            system_font: text_font.clone(),
            text_font,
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

    /// The same style when it is dark.
    pub(crate) fn by_night(&self, cx: &App) -> Self {
        self.wearing(self.theme, true, cx)
    }

    /// The same style with another theme.
    pub(crate) fn wearing(&self, theme: &'static Look, dark: bool, cx: &App) -> Self {
        let accent = cx.global::<System>().accent;
        let colors = Colors::new(self.platform, dark, accent, theme.tones.as_ref(), self.through);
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
    let fonts = cx.text_system().all_font_names();
    let style = Style::new(Platform::current(), dark, accent, worn(cx), seen_through(cx), &fonts)
        .with_text(scale)
        .with_reading(cx.global::<ReadingFont>(), &fonts);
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

    /// Another size than usual, for a headline or a large number. With a line as high as the fonts of all systems are. In a lower one the end of a g is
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

#[cfg(test)]
mod tests {
    use super::*;

    const PLATFORMS: [Platform; 3] = [Platform::Windows, Platform::MacOs, Platform::Gnome];

    /// `docs/reading.md` says why.
    #[test]
    fn text_is_large_enough_with_room_between_the_lines() {
        for platform in PLATFORMS {
            for text in [1., 1.15, 1.3, 1.5] {
                let all = Metrics::of(platform, text);
                for Letters { size, line } in [all.fine, all.caption, all.body, all.reading, all.subtitle, all.code] {
                    assert!(size >= px(12.) && line >= size * 1.3, "{platform:?} at {text}: {size} in {line}");
                }
                assert!(all.reading.size > all.body.size && all.body.size > all.caption.size);
                assert!(all.reading.line >= all.reading.size * 1.45, "{platform:?} at {text}");
            }
        }
    }

    #[test]
    fn a_font_that_is_not_there_changes_nothing() {
        let fonts = ["Literata".to_owned()];
        let accent = || Accent::from_one(gpui_kit::rgb(0x0067c0).into());
        let system = || Style::new(Platform::Windows, false, accent(), &hub_themes::themes()[0], None, &fonts);
        let chosen = |name: &str, everywhere| ReadingFont { name: Some(name.to_owned().into()), everywhere };
        assert_eq!(system().with_reading(&chosen("Papyrus", true), &fonts), system());
        let read = system().with_reading(&chosen("Literata", false), &fonts);
        assert_eq!((read.reading_font.as_ref(), &read.text_font), ("Literata", &system().text_font));
        assert_eq!(system().with_reading(&chosen("Literata", true), &fonts).text_font.as_ref(), "Literata");
    }
}
