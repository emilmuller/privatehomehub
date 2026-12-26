//! Turns the color of a calendar or a label into the shades that go with the app's look.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Hsla, Rgba, SharedString, Window, black, div, px, rgb, white};
use hub_colors::{Greys, Hue};
use hub_ui::{ActiveStyle, Style, StyledText, Swatch, Swatches, contrast, legible};

/// Lets people pick a colour. One that came from another service stays among them.
pub fn color_dots(current: &str, on_pick: impl Fn(String, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let label = div().text_label(&cx.style()).child("Color");
    div().flex().flex_col().gap(px(6.)).child(label).child(swatches(current, on_pick, cx)).into_any_element()
}

/// The same without a label, for a place where everybody sees what gets the color.
pub fn swatches(current: &str, on_pick: impl Fn(String, &mut Window, &mut App) + 'static, cx: &App) -> Swatches {
    let style = cx.style();
    let foreign = Hue::written(current).is_none().then(|| (current.to_owned(), "Custom"));
    let ours = Hue::ALL.map(|hue| (hue.hex().to_owned(), hue.name()));
    let (colors, names): (Vec<_>, Vec<_>) = foreign.into_iter().chain(ours).unzip();
    let dots = colors.iter().zip(names);
    let dots = dots.map(|(color, name)| Swatch { color: Tint::of(color, &style).plain, name: name.into(), icon: None });
    let dots = dots.collect();
    let picked = colors.iter().position(|color| color.eq_ignore_ascii_case(current));
    Swatches::new("color", "Color", dots, picked, move |index, window, cx| on_pick(colors[index].clone(), window, cx))
}

#[derive(Clone, Copy)]
pub struct Tint {
    /// The color itself, for what has no words on it: dots, bars and boxes to tick.
    pub plain: Hsla,
    /// A sign on that, such as a tick.
    pub on_plain: Hsla,
    /// A little deeper, so that words on it can be read: what somebody is dragging.
    pub solid: Hsla,
    pub on_solid: Hsla,
    /// A quiet surface for events between the hours. Opaque, so that lines do not shine through.
    pub soft: Hsla,
    pub soft_hover: Hsla,
    /// The same for whole days, a little stronger.
    pub whole: Hsla,
    pub whole_hover: Hsla,
    /// Text on these surfaces.
    pub text: Hsla,
    /// What matters less on `soft`, such as the time under the name of an event.
    pub text_quiet: Hsla,
}

/// The name of an event on one line.
pub fn name(title: &str) -> Div {
    div().flex_1().min_w_0().truncate().child(SharedString::from(title.to_owned()))
}

impl Tint {
    pub fn of(color: &str, style: &Style) -> Self {
        Self::on(page(style.dark), color, style.dark)
    }

    fn on(under: Hsla, color: &str, dark: bool) -> Self {
        let hue = Hue::written(color);
        let base: Hsla = match hue {
            Some(hue) => rgb(hue.fill(dark)).into(),
            // One from elsewhere may be as light or as dark as the page.
            None => {
                let number = u32::from_str_radix(color.trim_start_matches('#'), 16);
                let base: Hsla = rgb(number.unwrap_or(Hue::Blue.fill(dark))).into();
                Hsla { l: if dark { base.l.clamp(0.46, 0.60) } else { base.l.clamp(0.40, 0.56) }, ..base }
            }
        };
        let ink = hue.map_or(base, |hue| rgb(hue.ink(dark)).into());
        // What the system itself uses where a color has to be deeper.
        let deep = hue.map_or(base, |hue| rgb(hue.ink(false)).into());
        let (solid, on_solid) = filled(base, deep);
        let shade = |day: f32, night: f32| mix(under, base, if dark { night } else { day });
        // All of it is as in the Calendar of macOS 27, where the color of a block at night lies on black.
        let block = |day: f32, night: f32| if dark { mix(black(), base, night) } else { shade(day, 0.) };
        let (soft, soft_hover) = (block(0.15, 0.31), block(0.23, 0.39));
        let whole_hover = shade(0.34, 0.40);
        let text = if dark { ink } else { mix(black(), base, 0.5) };
        let text_quiet = if dark { mix(soft, ink, 0.8) } else { mix(black(), base, 0.75) };
        Self {
            plain: base,
            on_plain: if contrast(white(), base) < 2. { on_solid } else { white() },
            solid,
            on_solid,
            soft,
            soft_hover,
            whole: shade(0.25, 0.30),
            whole_hover,
            text: legible(legible(text, whole_hover, READABLE), soft_hover, READABLE),
            text_quiet: legible(text_quiet, soft_hover, READABLE),
        }
    }

    /// For what is over: closer to the page, but opaque, so that no line shows through.
    pub fn faded(self, style: &Style) -> Self {
        self.faded_on(page(style.dark))
    }

    fn faded_on(self, under: Hsla) -> Self {
        let paler = |color| mix(color, under, 0.5);
        let (solid, whole_hover) = (paler(self.solid), paler(self.whole_hover));
        let text = mix(self.text, under, 0.42);
        let on_solid = legible(text, solid, READABLE);
        let soft_hover = paler(self.soft_hover);
        Self {
            plain: paler(self.plain),
            on_plain: self.on_plain,
            solid,
            on_solid,
            soft: mix(self.soft, under, 0.45),
            soft_hover,
            whole: mix(self.whole, under, 0.45),
            whole_hover,
            text: legible(legible(text, whole_hover, READABLE), soft_hover, READABLE),
            text_quiet: legible(mix(self.text_quiet, under, 0.42), soft_hover, READABLE),
        }
    }
}

/// How much text has to stand out, by the guidelines for accessibility.
const READABLE: f32 = 4.5;

/// How much white has to stand out from a color for the same color to be left once it is dark enough for white text.
/// Below it are yellow, which would become brown, and orange, green and what is close to them.
const STAYS_ITSELF: f32 = 3.;

/// The ground and the text on it. White looks best, as on a Mac, wherever the color stays itself with it. `deep` is a deeper
/// one of the same color.
fn filled(color: Hsla, deep: Hsla) -> (Hsla, Hsla) {
    if contrast(white(), color) >= STAYS_ITSELF {
        return (legible(deep, white(), READABLE), white());
    }
    let ink = Hsla { l: 0.10, s: color.s.min(0.6), ..color };
    (legible(color, ink, READABLE), ink)
}

/// The page as if it were opaque.
pub fn page(dark: bool) -> Hsla {
    rgb(Greys::of(dark).page).into()
}

fn mix(under: Hsla, over: Hsla, amount: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (under.into(), over.into());
    let part = |a: f32, b: f32| a + (b - a) * amount;
    Rgba { r: part(a.r, b.r), g: part(a.g, b.g), b: part(a.b, b.b), a: 1. }.into()
}

/// The lit and the dark part of a small moon.
pub fn moon(style: &Style) -> (Hsla, Hsla) {
    let (lit, unlit) = if style.dark { (0xf3ecd2, 0x4a4d63) } else { (0xf6c95c, 0xc9cede) };
    (rgb(lit).into(), rgb(unlit).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_read_on_every_color() {
        for dark in [false, true] {
            // The ones to pick from, and whatever other programs send.
            for color in
                Hue::ALL.map(Hue::hex).into_iter().chain(["#FFFFFF", "#000000", "#FFFF00", "#0000FF", "#808080"])
            {
                let tint = Tint::on(page(dark), color, dark);
                for (when, tint) in [("now", tint), ("over", tint.faded_on(page(dark)))] {
                    for (text, ground) in [
                        (tint.on_solid, tint.solid),
                        (tint.text, tint.soft),
                        (tint.text, tint.soft_hover),
                        (tint.text, tint.whole),
                        (tint.text, tint.whole_hover),
                        (tint.text_quiet, tint.soft),
                        (tint.text_quiet, tint.soft_hover),
                    ] {
                        let is = contrast(text, ground);
                        assert!(is >= 4.4, "{color} {when} dark={dark}: {is}");
                    }
                }
            }
        }
    }
}
