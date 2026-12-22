use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, ElementId, Hsla, Pixels, Role, SharedString, Transformation,
    Window, div, linear_color_stop, linear_gradient, percentage, px, svg, transparent_black,
};

use crate::{ActiveStyle, Icon, Platform, Style, StyledText, button::OnClick, focus::KeyboardFocus};

/// A surface that holds things that belong together.
#[derive(IntoElement, Default)]
pub struct Card {
    children: Vec<AnyElement>,
    flush: bool,
}

impl Card {
    pub fn new() -> Self {
        Self::default()
    }

    /// Without padding, for rows that reach the edges.
    pub fn flush(mut self) -> Self {
        self.flush = true;
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        div()
            .flex()
            .flex_col()
            .w_full()
            .rounded(style.metrics.card_radius)
            .border_1()
            .border_color(style.colors.card_border)
            .bg(style.colors.card)
            .when(!self.flush, |this| this.p(px(16.)).gap(px(12.)))
            .children(self.children)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Success,
    Caution,
    Critical,
}

/// Says something about the page: what went wrong, or that it went well.
#[derive(IntoElement)]
pub struct Notice {
    tone: Tone,
    title: SharedString,
    text: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl Notice {
    pub fn new(tone: Tone, title: impl Into<SharedString>) -> Self {
        Self { tone, title: title.into(), text: None, children: Vec::new() }
    }

    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }
}

impl ParentElement for Notice {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let (icon, color, background) = match self.tone {
            Tone::Info => (Icon::Info, c.accent_text, c.info_background),
            Tone::Success => (Icon::Success, c.success, c.success_background),
            Tone::Caution => (Icon::Warning, c.caution, c.caution_background),
            Tone::Critical => (Icon::Error, c.critical, c.critical_background),
        };
        div()
            .id("notice")
            .role(if self.tone == Tone::Critical { Role::Alert } else { Role::Status })
            .aria_label(self.title.clone())
            .flex()
            .w_full()
            .gap(px(12.))
            .p(px(12.))
            .rounded(style.metrics.control_radius)
            .border_1()
            .border_color(c.card_border)
            .bg(background)
            .child(icon.size(px(16.)).mt(px(2.)).text_color(color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_strong(&style).child(self.title))
                    .children(self.text.map(|text| div().text_body(&style).text_color(c.text_secondary).child(text)))
                    .children(self.children),
            )
    }
}

/// A person as a coloured circle with initials. The same name always gets the same colour.
#[derive(IntoElement)]
pub struct Avatar {
    name: SharedString,
    size: Pixels,
}

impl Avatar {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), size: px(32.) }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let number = self.name.chars().fold(7_u32, |hash, c| hash.wrapping_mul(31).wrapping_add(c as u32));
        let hue = (number % 360) as f32 / 360.0;
        let shade = |turn: f32, lightness| Hsla { h: (hue + turn).fract(), s: 0.52, l: lightness, a: 1.0 };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size)
            .rounded_full()
            .bg(linear_gradient(
                150.,
                linear_color_stop(shade(0.0, 0.58), 0.),
                linear_color_stop(shade(0.09, 0.42), 1.),
            ))
            .font_family(style.text_font.clone())
            .text_size(self.size * 0.4)
            .line_height(self.size)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(gpui_kit::white())
            .child(initials(&self.name))
    }
}

fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|word| word.chars().next());
    let first = words.next();
    let last = words.next_back();
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}

/// Turns until whatever it stands for is done.
pub fn progress_ring(id: impl Into<ElementId>, size: Pixels, cx: &App) -> impl IntoElement {
    progress_ring_on(id, size, cx.style().colors.accent)
}

pub fn progress_ring_on(id: impl Into<ElementId>, size: Pixels, color: Hsla) -> impl IntoElement {
    svg().path("icons/loader-circle.svg").flex_none().size(size).text_color(color).with_animation(
        id,
        Animation::new(Duration::from_millis(900)).repeat(),
        |ring, turn| ring.with_transformation(Transformation::rotate(percentage(turn))),
    )
}

/// One place to go in the navigation on the left.
#[derive(IntoElement)]
pub struct NavItem {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    selected: bool,
    on_click: OnClick,
}

impl NavItem {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), icon, label: label.into(), selected: false, on_click: Rc::new(on_click) }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl RenderOnce for NavItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let on_click = self.on_click;
        let solid = style.platform == Platform::MacOs && self.selected;
        let rest = match (self.selected, solid) {
            (_, true) => c.accent,
            (true, _) => c.subtle_hover,
            _ => transparent_black(),
        };
        div()
            .id(self.id)
            .role(Role::Tab)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .h(style.metrics.nav_height)
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .bg(rest)
            .text_body(&style)
            .when(solid, |this| this.text_color(c.on_accent))
            .track_focus(&focus.handle)
            .when(!solid, |this| this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)))
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .when(style.platform == Platform::Windows && self.selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(style.metrics.nav_height / 2. - px(8.))
                        .w(px(3.))
                        .h(px(16.))
                        .rounded_full()
                        .bg(c.accent),
                )
            })
            .child(self.icon.size(px(16.)))
            .child(div().flex_1().min_w_0().truncate().child(self.label))
            .children(focus.ring(style.metrics.control_radius, &style))
    }
}

/// A name and a value, for people who like to know exactly.
pub fn details_row(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    mono: bool,
    style: &Style,
) -> impl IntoElement {
    div().flex().gap(px(16.)).child(div().flex_none().w(px(112.)).text_caption(style).child(label.into())).child(
        div()
            .flex_1()
            .min_w_0()
            .text_caption(style)
            .text_color(style.colors.text)
            .when(mono, |this| this.font_family(style.mono_font.clone()))
            .child(value.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn initials_come_from_the_first_and_last_name() {
        assert_eq!(initials("Emil"), "E");
        assert_eq!(initials("ada maria lovelace"), "AL");
        assert_eq!(initials("Åse Ødegård"), "ÅØ");
        assert_eq!(initials("  "), "");
    }
}
