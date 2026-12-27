use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, Hsla, RenderOnce, Window, div, px};
use hub_ui::{ActiveStyle, Icon, StyledText, high, pt, wide};
use jiff::civil::Date;

use crate::tint::Tint;

/// A day, as on a calendar on the wall that loses a leaf every night. Wherever a page is about one event, invitation or
/// appointment, it stands in front of it.
#[derive(IntoElement)]
pub struct Leaf {
    day: Option<Date>,
    /// What is on it without a day.
    sign: Icon,
    band: Option<(Hsla, Hsla)>,
    is_over: bool,
}

impl Leaf {
    /// Without a day, there is a tick on it.
    pub fn new(day: impl Into<Option<Date>>) -> Self {
        Self { day: day.into(), sign: Icon::Check, band: None, is_over: false }
    }

    /// With this on it instead of a tick, for something that has nothing to do with a day.
    pub fn sign(icon: Icon) -> Self {
        Self { sign: icon, ..Self::new(None) }
    }

    /// With the month on this color, such as that of its calendar. It is gray otherwise.
    pub fn tint(self, tint: &Tint) -> Self {
        self.band(tint.solid, tint.on_solid)
    }

    pub fn band(mut self, color: Hsla, words: Hsla) -> Self {
        self.band = Some((color, words));
        self
    }

    /// It is quiet: there is nothing left to do about it.
    pub fn over(mut self, is_over: bool) -> Self {
        self.is_over = is_over;
        self
    }
}

impl RenderOnce for Leaf {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let leaf = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(wide(54.))
            .h(high(62.))
            .rounded(px(12.))
            .overflow_hidden()
            .bg(c.control)
            .border_1()
            .border_color(c.control_border);
        let small = |words: String| -> Div { div().text_fine(&style).font_weight(FontWeight::SEMIBOLD).child(words) };
        let Some(day) = self.day else {
            return leaf.justify_center().child(self.sign.size(px(22.)).text_color(c.text_secondary));
        };
        let (band, on_band) = self.band.filter(|_| !self.is_over).unwrap_or((c.selected, c.text_secondary));
        let month = small(day.strftime("%b").to_string()).text_color(on_band);
        leaf.child(div().flex().w_full().justify_center().py(px(1.)).bg(band).child(month)).child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_as_sign(0.88, pt(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if self.is_over { c.text_secondary } else { c.text })
                        .child(day.day().to_string()),
                )
                .child(small(day.strftime("%a").to_string()).text_color(c.text_secondary)),
        )
    }
}
