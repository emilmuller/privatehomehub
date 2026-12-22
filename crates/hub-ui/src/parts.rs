use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, ClickEvent, ElementId, FontWeight, Hsla, Pixels, Role,
    SharedString, SpringAnimation, Transformation, Window, div, linear_color_stop, linear_gradient, percentage, px,
    rgb, svg, transparent_black,
};

use crate::{
    ActiveStyle, Icon, Style, StyledText,
    button::OnClick,
    focus::KeyboardFocus,
    glass::{glass, glow_through},
    motion::{GLIDE, Warm, blend, hovered},
};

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
        let radius = cx.style().metrics.card_radius;
        div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .rounded(radius)
            .child(glass(radius))
            .when(!self.flush, |this| this.p(px(20.)).gap(px(12.)))
            .children(self.children)
    }
}

/// A card that leads somewhere, and lights up under the pointer.
#[derive(IntoElement)]
pub struct Tile {
    id: ElementId,
    name: SharedString,
    children: Vec<AnyElement>,
    on_click: OnClick,
}

impl Tile {
    /// `name` is what a screen reader says.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), name: name.into(), children: Vec::new(), on_click: Rc::new(on_click) }
    }
}

impl ParentElement for Tile {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Tile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let radius = style.metrics.card_radius;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let lit = *hovered.read(cx);
        let on_click = self.on_click;
        // The glass moves, and what the pointer is over does not. Otherwise its lower edge would flicker.
        let sheet = div().absolute().inset_0().flex().flex_col().warm(&self.id, lit, move |this, light| {
            this.top(px(-2. * light)).bottom(px(2. * light)).child(glow_through(radius, light))
        });
        div()
            .id(self.id)
            .role(Role::Link)
            .aria_label(self.name)
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .p(px(20.))
            .rounded(radius)
            .cursor_pointer()
            .track_focus(&focus.handle)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(sheet)
            .children(self.children)
            .children(focus.ring(radius, &style))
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
            .px(px(14.))
            .py(px(12.))
            .rounded(style.metrics.control_radius + px(2.))
            .border_1()
            .border_color(color.opacity(0.22))
            .bg(background)
            .child(icon.size(px(17.)).mt(px(1.5)).text_color(color))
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
        let (light, deep) = colors_of(&self.name);
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size)
            .rounded_full()
            .bg(linear_gradient(145., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
            .shadow(vec![BoxShadow::new(px(0.), px(1.), gpui_kit::white().opacity(0.35)).inset()])
            .font_family(style.text_font.clone())
            .text_size(self.size * 0.38)
            .line_height(self.size)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(gpui_kit::white())
            .child(initials(&self.name))
    }
}

/// Colours that look good together, light and deep.
const PORTRAITS: [(u32, u32); 12] = [
    (0xf5bd85, 0xd66f58),
    (0x93ccba, 0x3b8c86),
    (0xc9abe9, 0x7a60c2),
    (0xa2bff2, 0x4f6fc7),
    (0xf3abbb, 0xc25a7b),
    (0xecd487, 0xb9832b),
    (0xb1d594, 0x558a45),
    (0x95d5ea, 0x3480a8),
    (0xf0a08c, 0xb34a4f),
    (0xd3b69c, 0x8c6247),
    (0xe3a6dc, 0x9a4e9d),
    (0xa7b4c9, 0x56678a),
];

/// The two colours that stand for a name, light and deep. The same name always gets the same ones.
pub fn colors_of(name: &str) -> (Hsla, Hsla) {
    let (light, deep) = PORTRAITS[portrait(name)];
    (rgb(light).into(), rgb(deep).into())
}

fn portrait(name: &str) -> usize {
    // FNV-1a, because it spreads short names well.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    hash as usize % PORTRAITS.len()
}

fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|word| word.chars().next());
    let first = words.next();
    let last = words.next_back();
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}

/// Turns until whatever it stands for is done.
pub fn progress_ring(id: impl Into<ElementId>, size: Pixels, cx: &App) -> impl IntoElement {
    progress_ring_on(id, size, cx.style().colors.accent_text)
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
        let radius = style.metrics.control_radius + px(2.);
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let on_click = self.on_click;
        let lit = self.selected || *hovered.read(cx);
        let id = self.id.clone();
        let (cold, warm, over) = (style.colors.text_secondary, style.colors.text, style.colors.subtle_hover);
        let over = if self.selected { transparent_black() } else { over };
        div()
            .id(self.id)
            .role(Role::Tab)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(13.))
            .h(style.metrics.nav_height)
            .px(px(14.))
            .rounded(radius)
            .text_body(&style)
            .font_weight(FontWeight::MEDIUM)
            .track_focus(&focus.handle)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(if self.selected {
                self.icon.size(px(18.)).text_color(style.colors.accent_text)
            } else {
                self.icon.size(px(18.))
            })
            .child(div().flex_1().min_w_0().truncate().child(self.label))
            .children(focus.ring(radius, &style))
            .warm(&id, lit, move |this, light| {
                this.text_color(blend(cold, warm, light)).bg(blend(transparent_black(), over, light))
            })
    }
}

/// The places to go, with a light that glides to the one you are at.
#[derive(IntoElement, Default)]
pub struct Navigation {
    items: Vec<NavItem>,
}

impl Navigation {
    pub fn new(items: impl IntoIterator<Item = NavItem>) -> Self {
        Self { items: items.into_iter().collect() }
    }
}

impl RenderOnce for Navigation {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let (height, gap) = (style.metrics.nav_height, px(3.));
        let at = self.items.iter().position(|item| item.selected);
        let light = at.map(|index| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(height)
                .rounded(style.metrics.control_radius + px(2.))
                .bg(c.glow_along())
                .border_1()
                .border_color(c.glow_border)
                .with_spring("light", SpringAnimation::new(GLIDE).to(index as f32), move |this, place| {
                    this.top((height + gap) * place)
                })
        });
        div().relative().flex().flex_col().gap(gap).children(light).children(self.items)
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
