//! The colour system. Every colour in the app has one meaning, and it is the same in every window:
//!
//! - **Neutral** is the rule: text, surfaces, lines and controls. It follows the greys of the system, with a
//!   hint of the theme that somebody chose.
//! - **Accent** is the colour of the theme, or the one somebody chose for their computer. It says "this is you": what you
//!   can press, what you have selected, what you said, and today.
//! - **Waiting** is the only orange. Something is new, or needs you.
//! - **Critical** is the only red. It is about to be gone, or it went wrong.
//!
//! The last two are the same in every theme, and a theme has no say in how well anything can be read.
//!
//! No page has colours of its own. Only what belongs to something carries another one: the colour somebody gave a
//! calendar, a face, a photo, an icon.

use gpui_kit::{Hsla, Rgba, rgba};
use hub_glass::Through;
use hub_themes::Tones;

use crate::{
    motion::blend,
    people::colors_of,
    style::Platform,
    system::{Accent, Shades},
    window_glass::Transparency,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub text_disabled: Hsla,

    /// Behind the one thing to do, and what is switched on.
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_pressed: Hsla,
    pub on_accent: Hsla,
    /// The accent where it has to be read, such as in links.
    pub accent_text: Hsla,
    /// A breath of it, behind what is selected.
    pub selected: Hsla,
    pub selected_border: Hsla,
    /// Behind selected words, such as in a text field.
    pub selected_text: Hsla,
    /// Behind what you said yourself. There may be a lot of it, so in the dark it is a little calmer than the accent.
    pub said: Hsla,
    pub on_said: Hsla,

    /// Behind a number of new things.
    pub waiting: Hsla,
    pub on_waiting: Hsla,
    pub waiting_text: Hsla,
    pub waiting_background: Hsla,

    /// Behind the number on the icon of an app.
    pub alert: Hsla,
    pub critical: Hsla,
    pub critical_background: Hsla,
    /// Behind a warning that somebody may get hurt, solid and the same everywhere. White words read well on it.
    pub danger: Hsla,
    /// What is new in a text that was changed. What is gone has the critical color.
    pub added: Hsla,
    /// Lines of a text have these very lightly behind them.
    pub added_line: Hsla,
    pub removed_line: Hsla,

    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_pressed: Hsla,
    pub control_disabled: Hsla,
    pub control_border: Hsla,
    pub field: Hsla,
    pub field_focused: Hsla,
    pub field_edge: Hsla,

    /// Behind a file, solid, because its line numbers cover what is under them.
    pub code: Hsla,

    pub subtle_hover: Hsla,
    pub subtle_pressed: Hsla,
    /// The row of a list where somebody is.
    pub here: Hsla,
    pub divider: Hsla,

    /// The tone that everything else is made from.
    pub window: Hsla,
    /// Where people read and work, on the [`ground`](crate::ground) of a window. It is calmer there, see
    /// [`page_fill`](crate::page_fill).
    pub page: Hsla,
    /// What a page looks like on average, and solid, for whoever has to know what is behind something.
    pub pane: Hsla,
    /// What stands in front of a few that are like it, such as the tab that is open.
    pub in_front: Hsla,
    /// What belongs together on a page.
    pub card: Hsla,
    pub card_border: Hsla,
    /// Solid, for what floats: menus and dialogs.
    pub flyout: Hsla,
    pub flyout_border: Hsla,
    pub shadow: Hsla,

    pub focus_outer: Hsla,
    pub focus_inner: Hsla,

    /// The ground on which words are the hardest to read.
    hardest: Hsla,
}

const WHITE: u32 = 0xffffff;
const BLACK: u32 = 0x000000;
const CRITICAL_BY_NIGHT: u32 = 0xff99a4;

/// The ground on which words are the hardest to read, which they are all checked against: what a window looks like with
/// the worst color behind it.
fn hardest(tone: Hsla, dark: bool, through: Option<Transparency>) -> Hsla {
    let Some(much) = through else { return tone };
    let (tone, through) = clear_tone(tone, dark, much);
    worst(tone, dark, &through)
}

/// The tone of a window that one sees through. A theme that is very light at night or very dark by day covers a little more
/// than people have chosen, so that black and white words still read well on it.
pub(crate) fn clear_tone(tone: Hsla, dark: bool, much: Transparency) -> (Hsla, Through) {
    let words = rgb(if dark { WHITE } else { BLACK });
    let (mut covers, through) = much.of_glass(dark);
    while covers < 1. && contrast(words, worst(tone.opacity(covers), dark, &through)) < 8.6 {
        covers += 0.01;
    }
    (tone.opacity(covers.min(1.)), through)
}

/// What is left of the color on which words are the hardest to read. It is one of those that have all or nothing of red,
/// green and blue, because everything else ends up between them.
fn worst(tone: Hsla, dark: bool, through: &Through) -> Hsla {
    let seen = (0..8).map(|color| {
        let [r, g, b] = through.of([1, 2, 4].map(|part| if color & part != 0 { 1. } else { 0. }));
        over(tone, Rgba { r, g, b, a: 1. }.into())
    });
    let by_light = |a: &Hsla, b: &Hsla| luminance(*a).total_cmp(&luminance(*b));
    if dark { seen.max_by(by_light) } else { seen.min_by(by_light) }.unwrap_or(tone)
}

/// What words stand on, at its worst. A theme can have a tone that is even harder than the ground.
fn words_stand_on(pane: Hsla, hardest: Hsla, dark: bool) -> Hsla {
    if (luminance(pane) > luminance(hardest)) == dark { pane } else { hardest }
}

/// The greys that a system uses for its own apps.
struct Greys {
    window: Hsla,
    flyout: Hsla,
}

impl Greys {
    fn of(platform: Platform, dark: bool) -> Self {
        let [window, flyout] = match (platform, dark) {
            // Measured on macOS 27.
            (Platform::Windows | Platform::MacOs, true) => [0x252526, 0x323234],
            (Platform::Windows | Platform::MacOs, false) => [0xededee, 0xfcfcfc],
            (Platform::Gnome, true) => [0x2e2e32, 0x36363a],
            (Platform::Gnome, false) => [0xebebed, WHITE],
        }
        .map(rgb);
        Self { window, flyout }
    }

    /// The same greys with a hint of the tone of a theme, as macOS takes one from the picture on the desktop. More of it
    /// would compete with what is in a window: photos, the accent and what others have written.
    fn toned(self, tone: Hsla) -> Self {
        let hint = |grey: Hsla| Hsla { h: tone.h, s: (tone.s * 0.2).min(0.12), ..grey };
        Self { window: hint(self.window), flyout: hint(self.flyout) }
    }
}

impl Colors {
    /// The color of the name of a person or a home where it is written, such as over a message. The same name always
    /// gets the same one, and it can be read like any other small text.
    pub fn of_name(&self, name: &str) -> Hsla {
        let dark = luminance(self.pane) <= 0.18;
        let (light, deep) = colors_of(name);
        legible(if dark { light } else { deep }, self.hardest, 5.)
    }

    /// How a see-through color looks on a page. For parts of a text, whose colors would otherwise lie on each other.
    pub fn on_pane(&self, color: Hsla) -> Hsla {
        over(color, self.pane)
    }

    /// `accent` is the one of the system. The tones of a theme bring another one.
    pub(crate) fn new(
        platform: Platform,
        dark: bool,
        accent: Accent,
        tones: Option<&Tones>,
        through: Option<Transparency>,
    ) -> Self {
        let greys = Greys::of(platform, dark);
        let (greys, accent) = match tones {
            Some(tones) => {
                let tone = if dark { tones.night } else { tones.day };
                (greys.toned(rgb(tone.0)), Accent::from_one(rgb(tones.accent.0)))
            }
            None => (greys, accent),
        };
        // Darker than what is around it, as in the apps of macOS, and by day lighter.
        let page = if dark { blend(greys.window, rgb(BLACK), 0.2) } else { rgb(WHITE) };
        let page = page.opacity(through.unwrap_or(Transparency::Off).of_page());
        let pane = over(page, greys.window);
        let ground = words_stand_on(pane, hardest(greys.window, dark, through), dark);
        // Lines and shades are the text colour, seen through.
        let ink = |opacity| clear(if dark { WHITE } else { BLACK }, opacity);
        let either = |light: Hsla, night: Hsla| if dark { night } else { light };

        let Shades { fill, text } = if dark { accent.dark } else { accent.light };
        // White where it reads well, because that is what people know from buttons.
        let on_accent = rgb(if contrast(rgb(WHITE), fill) >= 4.4 { WHITE } else { BLACK });
        let said = if dark { legible(fill, rgb(WHITE), 5.5) } else { fill };
        Self {
            // Pure white glows on a dark page, and a little less of it is read just as fast.
            text: ink(either_f(dark, 0.9, 0.93)),
            text_secondary: ink(readable(dark, ground, either_f(dark, 0.62, 0.78), 7.)),
            text_tertiary: ink(readable(dark, ground, either_f(dark, 0.55, 0.56), 5.)),
            text_disabled: ink(0.36),
            accent: fill,
            accent_hover: blend(fill, ground, 0.1),
            accent_pressed: blend(fill, ground, 0.2),
            on_accent,
            accent_text: legible(text, ground, 4.5),
            selected: fill.opacity(either_f(dark, 0.1, 0.18)),
            selected_border: fill.opacity(either_f(dark, 0.32, 0.42)),
            selected_text: fill.opacity(either_f(dark, 0.3, 0.45)),
            said,
            on_said: if dark { rgb(WHITE) } else { on_accent },
            waiting: rgb(0xffb02e),
            on_waiting: rgb(0x2b1700),
            waiting_text: legible(either(rgb(0x8f4e00), rgb(0xffc766)), ground, 4.55),
            waiting_background: either(clear(0xffb02e, 0.2), clear(0xffb02e, 0.13)),
            alert: rgb(0xe5342b),
            critical: legible(either(rgb(0xb3261e), rgb(CRITICAL_BY_NIGHT)), ground, 4.55),
            danger: rgb(0xb3261e),
            critical_background: either(clear(0xc42b1c, 0.08), clear(0xff5f6d, 0.15)),
            added: either(rgb(0x12733a), rgb(0x6fdc95)),
            added_line: either(rgb(0x14a44d), rgb(0x4fd183)),
            removed_line: either(rgb(0xe23b30), rgb(0xff7a88)),
            // Filled and without a line around them, as on a Mac. Only what people write in has a line.
            control: ink(either_f(dark, 0.06, 0.1)),
            control_hover: ink(either_f(dark, 0.09, 0.14)),
            control_pressed: ink(either_f(dark, 0.14, 0.19)),
            control_disabled: ink(either_f(dark, 0.035, 0.05)),
            control_border: ink(either_f(dark, 0.06, 0.07)),
            field: either(clear(WHITE, 0.85), ink(0.062)),
            field_focused: either(rgb(WHITE), greys.window.opacity(0.7)),
            field_edge: ink(either_f(dark, 0.15, 0.12)),
            code: over(ink(either_f(dark, 0.045, 0.065)), greys.flyout),
            subtle_hover: ink(either_f(dark, 0.045, 0.065)),
            subtle_pressed: ink(either_f(dark, 0.08, 0.1)),
            here: ink(0.1),
            divider: ink(either_f(dark, 0.08, 0.085)),
            window: greys.window,
            page,
            pane,
            hardest: ground,
            in_front: clear(WHITE, either_f(dark, 0.85, 0.11)),
            card: ink(either_f(dark, 0.032, 0.05)),
            card_border: ink(either_f(dark, 0.028, 0.035)),
            flyout: greys.flyout,
            flyout_border: ink(either_f(dark, 0.1, 0.11)),
            shadow: clear(BLACK, either_f(dark, 0.16, 0.42)),
            focus_outer: fill,
            focus_inner: either(clear(WHITE, 0.9), clear(BLACK, 0.7)),
        }
    }

    /// For what lies on the accent color, such as the selected row of a list.
    pub fn on_selected(&self) -> Self {
        let ink = |opacity| self.on_accent.opacity(opacity);
        // Away from the ink, so that words on it are easier to read than those beside it.
        let shade = clear(if self.on_accent.l > 0.5 { BLACK } else { WHITE }, 0.2);
        Self {
            text: ink(1.),
            text_secondary: ink(0.86),
            text_tertiary: ink(0.78),
            text_disabled: ink(0.5),
            accent_text: ink(1.),
            accent: ink(1.),
            accent_hover: ink(0.9),
            accent_pressed: ink(0.8),
            on_accent: self.accent,
            critical: ink(1.),
            critical_background: shade,
            waiting_text: ink(1.),
            waiting_background: shade,
            control: ink(0.2),
            control_hover: ink(0.28),
            control_pressed: ink(0.34),
            subtle_hover: ink(0.14),
            subtle_pressed: ink(0.22),
            here: self.accent,
            divider: ink(0.2),
            ..self.clone()
        }
    }

    /// For what lies right on a photo, which is dark enough there whatever the app looks like. The photo brings the
    /// colour, so what stands out here is white.
    pub fn on_photo(&self) -> Self {
        let white = |opacity| clear(WHITE, opacity);
        Self {
            text: white(1.),
            text_secondary: white(0.8),
            text_tertiary: white(0.68),
            text_disabled: white(0.4),
            accent: white(0.96),
            accent_hover: white(0.88),
            accent_pressed: white(0.78),
            on_accent: rgb(0x14171d),
            selected: white(0.16),
            selected_border: white(0.4),
            // As light as they have to be on glass over a photo that is not very dark.
            accent_text: legible(self.accent_text, rgb(0x505050), 4.5),
            critical: rgb(CRITICAL_BY_NIGHT),
            control: white(0.14),
            control_hover: white(0.22),
            control_pressed: white(0.3),
            control_border: white(0.),
            field: white(0.1),
            field_focused: clear(BLACK, 0.4),
            field_edge: white(0.22),
            subtle_hover: white(0.1),
            subtle_pressed: white(0.18),
            here: white(0.18),
            divider: white(0.12),
            // What lies there is a part of the picture that got lighter. It has no edge.
            card: white(0.12),
            card_border: white(0.),
            focus_outer: white(0.95),
            focus_inner: clear(BLACK, 0.6),
            ..self.clone()
        }
    }
}

/// How much of black or white it takes for text to be read that well on the ground, at least `opacity`. The smaller the
/// letters, the more contrast they need, and it is small text that is grey.
fn readable(dark: bool, ground: Hsla, opacity: f32, least: f32) -> f32 {
    let ink = if dark { WHITE } else { BLACK };
    let mut opacity = opacity;
    while opacity < 0.96 && contrast(over(clear(ink, opacity), ground), ground) < least {
        opacity += 0.01;
    }
    opacity
}

fn either_f(dark: bool, light: f32, night: f32) -> f32 {
    if dark { night } else { light }
}

pub(crate) fn rgb(value: u32) -> Hsla {
    rgba(value << 8 | 0xff).into()
}

/// A colour that lets through what is behind it.
pub(crate) fn clear(value: u32, opacity: f32) -> Hsla {
    Hsla { a: opacity, ..rgb(value) }
}

/// What it looks like when something see-through lies on something solid.
fn over(front: Hsla, back: Hsla) -> Hsla {
    let (f, b) = (front.to_rgb(), back.to_rgb());
    let mix = |f_: f32, b_: f32| f_ * f.a + b_ * (1. - f.a);
    Rgba { r: mix(f.r, b.r), g: mix(f.g, b.g), b: mix(f.b, b.b), a: 1. }.into()
}

fn luminance(color: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = color.to_rgb();
    let line = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b)
}

/// How well one reads on the other, from 1 to 21. The way the accessibility guidelines count it.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The colour, as much darker or lighter as it takes to go with the other one. People choose the wildest accents.
pub fn legible(color: Hsla, with: Hsla, least: f32) -> Hsla {
    let step = if luminance(with) > 0.18 { -0.01 } else { 0.01 };
    let mut color = color;
    while contrast(color, with) < least && (0.0..=1.0).contains(&(color.l + step)) {
        color.l += step;
    }
    color
}

#[cfg(test)]
mod tests {
    use hub_themes::{Color, themes};

    use super::*;

    const THROUGH: [Option<Transparency>; 4] =
        [None, Some(Transparency::High), Some(Transparency::Medium), Some(Transparency::Low)];

    fn reads_well(c: &Colors, what: &str) {
        for (ground, which) in [(c.pane, "usual"), (c.hardest, "hardest")] {
            reads_well_on(ground, c, &format!("{what} on the {which} ground"));
        }
    }

    fn reads_well_on(ground: Hsla, c: &Colors, what: &str) {
        let pairs = [
            (over(c.text, ground), ground, 7.),
            (over(c.text_secondary, ground), ground, 6.95),
            (over(c.text_tertiary, ground), ground, 4.95),
            (over(c.text_secondary, c.window), c.window, 5.5),
            (over(c.text_tertiary, c.window), c.window, 4.),
            (over(c.text, c.flyout), c.flyout, 7.),
            (c.accent_text, ground, 4.45),
            (c.on_accent, c.accent, 4.4),
            (c.on_said, c.said, 4.4),
            (c.on_waiting, c.waiting, 7.),
            (c.critical, ground, 4.5),
            (c.waiting_text, ground, 4.5),
            (c.of_name("Kari"), ground, 4.95),
            (c.of_name("The Bergs"), ground, 4.95),
        ];
        let selected = c.on_selected();
        let tags = [
            (selected.text, c.accent, 4.4),
            (selected.waiting_text, over(selected.waiting_background, c.accent), 4.4),
            (selected.critical, over(selected.critical_background, c.accent), 4.4),
        ];
        for (i, (front, back, least)) in pairs.into_iter().chain(tags).enumerate() {
            let is = contrast(front, back);
            assert!(is >= least, "pair {i} {what}: {is}");
        }
    }

    #[test]
    fn everything_reads_well_with_any_accent() {
        for accent in [0x0078d4, 0xffb900, 0xe81123, 0x00cc6a, 0x000000, 0xffffff, 0x767676, 0xff8cff] {
            for platform in [Platform::Windows, Platform::MacOs, Platform::Gnome] {
                for (dark, through) in [false, true].into_iter().flat_map(|dark| THROUGH.map(|it| (dark, it))) {
                    let colors = Colors::new(platform, dark, Accent::from_one(rgb(accent)), None, through);
                    reads_well(
                        &colors,
                        &format!("with {accent:06x} on {platform:?}, dark {dark}, through {through:?}"),
                    );
                }
            }
        }
    }

    #[test]
    fn everything_reads_well_with_any_theme() {
        let accent = Accent::from_one(rgb(0x0078d4));
        let odd = [[0xffffff, 0x000000, 0xffff00], [0x804020, 0x804020, 0x804020], [0xff0000, 0x00ff00, 0x0000ff]];
        let odd = odd
            .map(|[night, day, accent]| ("odd", Tones { night: Color(night), day: Color(day), accent: Color(accent) }));
        let own = themes().iter().filter_map(|theme| Some((theme.id, theme.tones?)));
        for (id, tones) in own.chain(odd) {
            for (dark, through) in [false, true].into_iter().flat_map(|dark| THROUGH.map(|it| (dark, it))) {
                let colors = Colors::new(Platform::Windows, dark, accent, Some(&tones), through);
                reads_well(&colors, &format!("in {id}, dark {dark}, through {through:?}"));
            }
        }
    }
}
