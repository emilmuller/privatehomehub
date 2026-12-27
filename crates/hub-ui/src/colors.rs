//! The colour system. Every colour in the app has one meaning, and it is the same in every window. They are made from the
//! colours of macOS 27 (`hub-colors`):
//!
//! - **Neutral** is the rule: text, surfaces, lines and controls. Its greys are those of the system.
//! - **Accent** is the colour that somebody chose for themselves, and blue to begin with. It says "this is you": what you can press, what you
//!   have selected, what you said, and today.
//! - **Waiting** is the only orange. Something is new, or needs you.
//! - **Critical** is the only red. It is about to be gone, or it went wrong.
//!
//! The last two are the same for everybody, and no accent has a say in how well anything can be read.
//!
//! No page has colours of its own. Only what belongs to something carries another one: the colour somebody gave a
//! calendar, a face, a photo, an icon. That is a [`Hue`], see [`hue`] and [`hue_text`](Colors::hue_text).

use gpui_kit::{Hsla, Rgba, rgba};
use hub_colors::Hue;
use hub_glass::Through;

use crate::{
    motion::blend,
    people::colors_of,
    style::{Platform, Style},
    system::{Accent, Shades},
    window_glass::Transparency,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub text_disabled: Hsla,

    /// For whatever is filled with it or has a line in it, such as what is switched on, a progress bar or a dot.
    pub accent: Hsla,
    /// The same behind words, such as on the one thing to do. A little deeper, so that they read well on it.
    pub accent_ground: Hsla,
    pub accent_hover: Hsla,
    pub accent_pressed: Hsla,
    pub on_accent: Hsla,
    /// The accent where it has to be read, such as in links.
    pub accent_text: Hsla,
    /// For the lines of an icon, which can be seen well before words can be read.
    pub accent_sign: Hsla,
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
    /// The ground of a button that deletes something, and the words on it.
    pub critical_control: Hsla,
    pub on_critical_control: Hsla,
    /// What day and what time it is, in a calendar. It is red on a Mac, whatever the accent color is.
    pub today: Hsla,
    pub on_today: Hsla,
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
    /// The line around what could not be told from what it lies on, such as paper on a white page.
    pub edge: Hsla,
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

/// The ground on which words are the hardest to read, which they are all checked against: what a window looks like with
/// the worst color behind it.
fn hardest(tone: Hsla, dark: bool, through: Option<Transparency>) -> Hsla {
    let Some(much) = through else { return tone };
    let (tone, through) = clear_tone(tone, dark, much);
    worst(tone, dark, &through)
}

/// The tone of a window that one sees through. It covers a little more than people have chosen where that is needed, so that black and white words still read well on it.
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

/// What words stand on, at its worst.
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
            (Platform::Windows | Platform::MacOs, dark) => {
                let greys = hub_colors::Greys::of(dark);
                [greys.window, greys.flyout]
            }
            (Platform::Gnome, true) => [0x2e2e32, 0x36363a],
            (Platform::Gnome, false) => [0xebebed, WHITE],
        }
        .map(rgb);
        Self { window, flyout }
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

    /// One of the colors of the system for words and small signs, as strong as it takes to be read on a page.
    pub fn hue_text(&self, hue: Hue) -> Hsla {
        legible(rgb(hue.ink(luminance(self.pane) <= 0.18)), self.hardest, 4.55)
    }

    /// How a see-through color looks on a page. For parts of a text, whose colors would otherwise lie on each other.
    pub fn on_pane(&self, color: Hsla) -> Hsla {
        over(color, self.pane)
    }

    /// `accent` is the one of the system.
    pub(crate) fn new(platform: Platform, dark: bool, accent: Accent, through: Option<Transparency>) -> Self {
        let greys = Greys::of(platform, dark);
        // Darker than what is around it, as in the apps of macOS, and by day lighter.
        let page = if dark { blend(greys.window, rgb(BLACK), 0.25) } else { rgb(WHITE) };
        let page = page.opacity(through.unwrap_or(Transparency::Off).of_page());
        let pane = over(page, greys.window);
        let ground = words_stand_on(pane, hardest(greys.window, dark, through), dark);
        // Lines and shades are the text colour, seen through.
        let ink = |opacity| clear(if dark { WHITE } else { BLACK }, opacity);
        let either = |light: Hsla, night: Hsla| if dark { night } else { light };

        let Shades { plain, fill, text } = if dark { accent.dark } else { accent.light };
        let sign = |hue: Hue| legible(rgb(hue.ink(dark)), ground, 4.55);
        let color = |hue: Hue| rgb(hue.fill(dark));
        // White where it reads well, because that is what people know from buttons.
        let on_accent = rgb(if contrast(rgb(WHITE), fill) >= 4.4 { WHITE } else { BLACK });
        let critical_control = color(Hue::Red).opacity(0.25);
        let said = if dark { legible(fill, rgb(WHITE), 5.5) } else { fill };
        Self {
            text: ink(readable(dark, ground, 0.85, 7.1)),
            // Apple has 0.5 for this, and 0.26 for what matters less. Both are hard to read when they are small.
            text_secondary: ink(readable(dark, ground, either_f(dark, 0.5, 0.55), 5.5)),
            text_tertiary: ink(readable(dark, ground, 0.5, 4.6)),
            text_disabled: ink(either_f(dark, 0.26, 0.25)),
            accent: plain,
            accent_ground: fill,
            accent_hover: blend(fill, ground, 0.1),
            accent_pressed: blend(fill, ground, 0.2),
            on_accent,
            accent_text: legible(text, ground, 4.5),
            // By night the accent itself is too dark for thin lines.
            accent_sign: if dark { legible(text, ground, 4.5) } else { legible(plain, ground, 3.) },
            selected: plain.opacity(either_f(dark, 0.1, 0.18)),
            selected_border: plain.opacity(either_f(dark, 0.32, 0.42)),
            selected_text: plain.opacity(either_f(dark, 0.3, 0.45)),
            said,
            on_said: if dark { rgb(WHITE) } else { on_accent },
            waiting: color(Hue::Orange),
            on_waiting: rgb(BLACK),
            waiting_text: sign(Hue::Orange),
            waiting_background: color(Hue::Orange).opacity(either_f(dark, 0.14, 0.16)),
            alert: color(Hue::Red),
            critical: sign(Hue::Red),
            danger: rgb(Hue::Red.ink(false)),
            critical_background: color(Hue::Red).opacity(either_f(dark, 0.09, 0.16)),
            critical_control,
            on_critical_control: legible(sign(Hue::Red), over(critical_control, ground), 4.55),
            today: either(rgb(Hue::Red.ink(false)), color(Hue::Red)),
            on_today: rgb(if dark { BLACK } else { WHITE }),
            added: sign(Hue::Green),
            added_line: color(Hue::Green),
            removed_line: color(Hue::Red),
            // Filled and without a line around them, as on a Mac. Only what people write in has a line.
            control: ink(either_f(dark, 0.075, 0.079)),
            control_hover: ink(either_f(dark, 0.1, 0.115)),
            control_pressed: ink(either_f(dark, 0.15, 0.17)),
            control_disabled: ink(either_f(dark, 0.04, 0.035)),
            control_border: ink(either_f(dark, 0.06, 0.07)),
            field: either(rgb(WHITE), clear(BLACK, 0.15)),
            field_focused: either(rgb(WHITE), clear(BLACK, 0.15)),
            field_edge: ink(either_f(dark, 0.08, 0.05)),
            code: over(ink(either_f(dark, 0.045, 0.065)), greys.flyout),
            subtle_hover: ink(either_f(dark, 0.045, 0.065)),
            subtle_pressed: ink(either_f(dark, 0.08, 0.1)),
            here: ink(0.1),
            divider: ink(either_f(dark, 0.1, 0.1)),
            window: greys.window,
            page,
            pane,
            hardest: ground,
            in_front: clear(WHITE, either_f(dark, 0.85, 0.11)),
            card: ink(0.031),
            edge: ink(either_f(dark, 0.08, 0.1)),
            flyout: greys.flyout,
            flyout_border: ink(either_f(dark, 0.1, 0.11)),
            shadow: clear(BLACK, either_f(dark, 0.16, 0.42)),
            focus_outer: plain,
            focus_inner: either(clear(WHITE, 0.9), clear(BLACK, 0.7)),
        }
    }

    /// For what lies on the accent color, such as the selected row of a list.
    pub fn on_selected(&self) -> Self {
        self.on_color(self.accent_ground, self.on_accent)
    }

    /// For what lies on the color of somebody's own messages.
    pub(crate) fn on_own_message(&self) -> Self {
        self.on_color(self.said, self.on_said)
    }

    /// For what lies on [`danger`](Self::danger).
    pub(crate) fn on_danger(&self) -> Self {
        self.on_color(self.danger, rgb(WHITE))
    }

    /// `ink` is black or white, whichever reads well on the ground.
    fn on_color(&self, ground: Hsla, ink: Hsla) -> Self {
        let is_white = ink.l > 0.5;
        let ink = |opacity| ink.opacity(opacity);
        // Gray and orange leave little room for words that stand back.
        let quiet = |opacity: f32| {
            let reads = |opacity| contrast(over(ink(opacity), ground), ground) >= 4.5;
            ink((0..)
                .map(|step| opacity + 0.02 * step as f32)
                .find(|opacity| *opacity >= 1. || reads(*opacity))
                .unwrap_or(1.)
                .min(1.))
        };
        // Away from the ink, so that words on it are easier to read than those beside it.
        let shade = |opacity| clear(if is_white { BLACK } else { WHITE }, opacity);
        Self {
            text: ink(1.),
            text_secondary: quiet(0.86),
            text_tertiary: quiet(0.78),
            text_disabled: ink(0.5),
            accent_text: ink(1.),
            accent_sign: ink(1.),
            accent: ink(1.),
            accent_ground: ink(1.),
            accent_hover: ink(0.9),
            accent_pressed: ink(0.8),
            on_accent: ground,
            critical: ink(1.),
            critical_background: shade(0.2),
            critical_control: shade(0.2),
            on_critical_control: ink(1.),
            waiting_text: ink(1.),
            waiting_background: shade(0.2),
            control: shade(0.16),
            control_hover: shade(0.24),
            control_pressed: shade(0.32),
            card: shade(0.12),
            subtle_hover: shade(0.12),
            subtle_pressed: shade(0.2),
            here: ground,
            divider: ink(0.2),
            ..self.clone()
        }
    }

    /// Whether these are for what lies on the accent color, where nothing in that color can be seen.
    pub fn are_on_selected(&self) -> bool {
        self.accent == self.text
    }

    /// For what lies right on a photo, which is dark enough there whatever the app looks like. The photo brings the
    /// colour, so what stands out here is white.
    pub fn on_photo(&self) -> Self {
        let white = |opacity| clear(WHITE, opacity);
        Self {
            text: white(1.),
            text_secondary: white(0.9),
            text_tertiary: white(0.78),
            text_disabled: white(0.4),
            accent: white(0.96),
            accent_ground: white(0.96),
            accent_hover: white(0.88),
            accent_pressed: white(0.78),
            on_accent: rgb(0x14171d),
            selected: white(0.16),
            selected_border: white(0.4),
            // As light as they have to be on glass over a photo that is not very dark.
            accent_text: legible(self.accent_text, rgb(0x505050), 4.5),
            accent_sign: legible(self.accent_text, rgb(0x505050), 4.5),
            critical: rgb(Hue::Red.ink(true)),
            on_critical_control: white(1.),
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
            edge: white(0.),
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

/// One of the colors of the system, for something that is filled with it, such as a bar of a chart.
pub fn hue(hue: Hue, style: &Style) -> Hsla {
    rgb(hue.fill(style.dark))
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
            (over(c.text_secondary, ground), ground, 5.45),
            (over(c.text_tertiary, ground), ground, 4.55),
            (over(c.text_secondary, c.window), c.window, 4.5),
            (over(c.text_tertiary, c.window), c.window, 4.),
            (over(c.text, c.flyout), c.flyout, 7.),
            (c.accent_text, ground, 4.45),
            (c.on_accent, c.accent_ground, 4.4),
            (c.on_said, c.said, 4.4),
            (c.on_waiting, c.waiting, 7.),
            (c.critical, ground, 4.5),
            (c.on_critical_control, over(c.critical_control, ground), 4.5),
            (c.on_today, c.today, 4.5),
            (c.waiting_text, ground, 4.5),
            (c.of_name("Kari"), ground, 4.95),
            (c.of_name("The Bergs"), ground, 4.95),
        ];
        let grounds = [(c.on_selected(), c.accent_ground), (c.on_own_message(), c.said), (c.on_danger(), c.danger)];
        let on_grounds = grounds.iter().flat_map(|(on, ground)| {
            [
                (on.text, *ground, 4.4),
                (over(on.text_secondary, *ground), *ground, 4.4),
                (over(on.text_tertiary, *ground), *ground, 4.4),
                (on.accent_text, *ground, 4.4),
                (on.on_accent, on.accent_ground, 4.4),
                (over(on.text_secondary, over(on.control, *ground)), over(on.control, *ground), 4.4),
                (on.waiting_text, over(on.waiting_background, *ground), 4.4),
                (on.critical, over(on.critical_background, *ground), 4.4),
            ]
        });
        for (i, (front, back, least)) in pairs.into_iter().chain(on_grounds).enumerate() {
            let is = contrast(front, back);
            assert!(is >= least, "pair {i} {what}: {is}");
        }
    }

    #[test]
    fn everything_reads_well_with_any_accent() {
        for accent in [0x0078d4, 0xffb900, 0xe81123, 0x00cc6a, 0x000000, 0xffffff, 0x767676, 0xff8cff] {
            for platform in [Platform::Windows, Platform::MacOs, Platform::Gnome] {
                for (dark, through) in [false, true].into_iter().flat_map(|dark| THROUGH.map(|it| (dark, it))) {
                    let colors = Colors::new(platform, dark, Accent::from_one(rgb(accent)), through);
                    reads_well(
                        &colors,
                        &format!("with {accent:06x} on {platform:?}, dark {dark}, through {through:?}"),
                    );
                }
            }
        }
    }
}
