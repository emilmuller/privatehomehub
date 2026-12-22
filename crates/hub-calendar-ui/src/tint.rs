//! Turns the colour of a calendar into the shades that go with the app's look.

use gpui_kit::prelude::*;
use gpui_kit::{Div, Hsla, Rgba, SharedString, div, linear_color_stop, linear_gradient, px, rgb};
use hub_ui::Style;

/// What people can pick from. Far enough apart to tell them from each other, also side by side.
pub const COLORS: [&str; 12] = [
    "#3F7AE0", "#00A3BF", "#12A383", "#4CAF50", "#A0B52B", "#E8B021", "#F0803C", "#E5534B", "#E0559A", "#A45BD6",
    "#6D66E3", "#7A8794",
];

#[derive(Clone, Copy)]
pub struct Tint {
    /// Filled: whole days in the month, dots.
    pub solid: Hsla,
    pub on_solid: Hsla,
    /// A quiet surface for events between the hours. Opaque, so that lines do not shine through.
    pub soft: Hsla,
    pub soft_hover: Hsla,
    /// Text on that surface.
    pub text: Hsla,
}

/// What everything that draws an event is called, so that its parts can react to the pointer together.
pub const EVENT: &str = "event";

/// The name of an event on one line. If it is too long, it ends softly instead of in the middle of a letter. `on` is the
/// color behind it, and `hover` the one while the pointer is over the event.
pub fn name(title: &str, on: Hsla, hover: Hsla) -> Div {
    let end =
        |color: Hsla| linear_gradient(90., linear_color_stop(color.opacity(0.), 0.), linear_color_stop(color, 1.));
    let soft = div().absolute().top_0().bottom_0().right_0().w(px(12.)).bg(end(on));
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(SharedString::from(title.to_owned()))
        .child(soft.group_hover(EVENT, move |this| this.bg(end(hover))))
}

impl Tint {
    pub fn of(color: &str, style: &Style) -> Self {
        let number = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x3f7ae0);
        let base: Hsla = rgb(number).into();
        let (solid, text) = if style.dark {
            (Hsla { l: base.l.clamp(0.46, 0.60), ..base }, Hsla { l: 0.86, s: base.s.min(0.75), ..base })
        } else {
            (Hsla { l: base.l.clamp(0.40, 0.56), ..base }, Hsla { l: 0.24, s: base.s.min(0.70), ..base })
        };
        let under = surface(style);
        let light: Rgba = solid.into();
        let brightness = 0.299 * light.r + 0.587 * light.g + 0.114 * light.b;
        Self {
            solid,
            on_solid: if brightness > 0.62 { gpui_kit::black().opacity(0.88) } else { gpui_kit::white() },
            soft: mix(under, solid, if style.dark { 0.30 } else { 0.17 }),
            soft_hover: mix(under, solid, if style.dark { 0.40 } else { 0.26 }),
            text,
        }
    }

    /// For what is over: closer to the page, but opaque, so that no line shows through.
    pub fn faded(self, style: &Style) -> Self {
        let paler = |color| mix(color, surface(style), 0.5);
        Self {
            solid: paler(self.solid),
            on_solid: self.on_solid,
            soft: mix(self.soft, surface(style), 0.45),
            soft_hover: paler(self.soft_hover),
            text: mix(self.text, surface(style), 0.42),
        }
    }
}

/// The page as if it were opaque.
pub fn surface(style: &Style) -> Hsla {
    let color = if style.dark { 0x1d2447 } else { 0xf7f5f5 };
    rgb(color).into()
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
