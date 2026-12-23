//! Turns the colour of a calendar into the shades that go with the app's look.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Div, Hsla, Rgba, SharedString, Window, div, linear_color_stop, linear_gradient, px, rgb,
    transparent_black,
};
use hub_ui::{ActiveStyle, Icon, Style, StyledText, legible};

/// What people can pick from. Far enough apart to tell them from each other, also side by side.
pub const COLORS: [&str; 12] = [
    "#3F7AE0", "#00A3BF", "#12A383", "#4CAF50", "#A0B52B", "#E8B021", "#F0803C", "#E5534B", "#E0559A", "#A45BD6",
    "#6D66E3", "#7A8794",
];

/// Lets people pick a colour. One that came from another service stays among them.
pub fn color_dots(current: &str, on_pick: impl Fn(String, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let style = cx.style();
    let is_ours = COLORS.iter().any(|color| color.eq_ignore_ascii_case(current));
    let on_pick = std::rc::Rc::new(on_pick);
    let dots = (!is_ours).then_some(current).into_iter().chain(COLORS).map(|color| {
        let (tint, picked) = (Tint::of(color, &style), color.eq_ignore_ascii_case(current));
        let (on_pick, color) = (on_pick.clone(), color.to_owned());
        div()
            .id(SharedString::from(color.clone()))
            .flex()
            .items_center()
            .justify_center()
            .size(px(30.))
            .rounded_full()
            .border_2()
            .border_color(if picked { tint.solid } else { transparent_black() })
            .cursor_pointer()
            .on_click(move |_, window, cx| on_pick(color.clone(), window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .rounded_full()
                    .bg(tint.solid)
                    .when(picked, |this| this.child(Icon::Check.size(px(12.)).text_color(tint.on_solid))),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_label(&style).child("Colour"))
        .child(div().flex().gap(px(6.)).children(dots.collect::<Vec<_>>()))
        .into_any_element()
}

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
        Self::on(page(style.dark), color, style.dark)
    }

    fn on(under: Hsla, color: &str, dark: bool) -> Self {
        let number = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x3f7ae0);
        let base: Hsla = rgb(number).into();
        let (solid, text) = if dark {
            (Hsla { l: base.l.clamp(0.46, 0.60), ..base }, Hsla { l: 0.86, s: base.s.min(0.75), ..base })
        } else {
            (Hsla { l: base.l.clamp(0.40, 0.56), ..base }, Hsla { l: 0.24, s: base.s.min(0.70), ..base })
        };
        let (solid, on_solid) = filled(solid);
        let soft_hover = mix(under, solid, if dark { 0.40 } else { 0.26 });
        Self {
            solid,
            on_solid,
            soft: legible(mix(under, solid, if dark { 0.30 } else { 0.17 }), text, READABLE),
            soft_hover: legible(soft_hover, text, READABLE),
            text,
        }
    }

    /// For what is over: closer to the page, but opaque, so that no line shows through.
    pub fn faded(self, style: &Style) -> Self {
        self.faded_on(page(style.dark))
    }

    fn faded_on(self, under: Hsla) -> Self {
        let paler = |color| mix(color, under, 0.5);
        let (solid, soft_hover) = (paler(self.solid), paler(self.soft_hover));
        let text = mix(self.text, under, 0.42);
        Self {
            solid,
            on_solid: legible(text, solid, READABLE),
            soft: mix(self.soft, under, 0.45),
            soft_hover,
            text: legible(text, soft_hover, READABLE),
        }
    }
}

/// How much text has to stand out, by the guidelines for accessibility.
const READABLE: f32 = 4.5;

/// The ground and the text on it. White looks best, as long as the color is still the same one when it is dark enough for
/// it. Yellow would become brown, so it gets dark text instead.
fn filled(color: Hsla) -> (Hsla, Hsla) {
    let darker = legible(color, gpui_kit::white(), READABLE);
    if color.l - darker.l <= 0.12 {
        return (darker, gpui_kit::white());
    }
    let ink = Hsla { l: 0.10, s: color.s.min(0.6), ..color };
    (legible(color, ink, READABLE), ink)
}

/// The page as if it were opaque.
pub fn page(dark: bool) -> Hsla {
    let color = if dark { 0x2a2a2c } else { 0xf7f5f5 };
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

#[cfg(test)]
mod tests {
    use hub_ui::contrast;

    use super::*;

    #[test]
    fn everything_can_be_read_on_every_color() {
        for dark in [false, true] {
            // The ones to pick from, and whatever other programs send.
            for color in COLORS.into_iter().chain(["#FFFFFF", "#000000", "#FFFF00", "#0000FF", "#808080"]) {
                let tint = Tint::on(page(dark), color, dark);
                for (when, tint) in [("now", tint), ("over", tint.faded_on(page(dark)))] {
                    for (text, ground) in
                        [(tint.on_solid, tint.solid), (tint.text, tint.soft), (tint.text, tint.soft_hover)]
                    {
                        let is = contrast(text, ground);
                        assert!(is >= 4.4, "{color} {when} dark={dark}: {is}");
                    }
                }
            }
        }
    }
}
