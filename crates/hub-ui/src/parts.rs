use std::{rc::Rc, time::Duration};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, ClickEvent, ElementId, FontWeight, Hsla, Pixels, Role,
    SharedString, SpringAnimation, Transformation, Window, div, percentage, px, svg, transparent_black,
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
    slim: bool,
}

impl Tile {
    /// `name` is what a screen reader says.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), name: name.into(), children: Vec::new(), on_click: Rc::new(on_click), slim: false }
    }

    /// Only as high as a line of text and only as wide as what is on it, next to each other.
    pub fn slim(mut self) -> Self {
        self.slim = true;
        self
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
        const SLIM: Pixels = px(42.);
        let radius = if self.slim { SLIM / 2. } else { style.metrics.card_radius };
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
            .map(|this| {
                if self.slim {
                    this.items_center().gap(px(9.)).h(SLIM).pl(px(15.)).pr(px(18.))
                } else {
                    this.flex_col().w_full().p(px(20.))
                }
            })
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

/// A home to go into. Without `on_click` it is only there to be seen.
#[derive(IntoElement)]
pub struct Door {
    id: ElementId,
    name: SharedString,
    note: SharedString,
    on_click: Option<OnClick>,
}

impl Door {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, note: impl Into<SharedString>) -> Self {
        Self { id: id.into(), name: name.into(), note: note.into(), on_click: None }
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }
}

impl RenderOnce for Door {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let radius = style.metrics.control_radius + px(5.);
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let opens = self.on_click.is_some();
        let lit = opens && *hovered.read(cx);
        let lamp = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(44.))
            .rounded_full()
            .when(opens, |this| this.bg(c.lamp()).text_color(c.on_accent))
            .when(!opens, |this| this.bg(c.subtle_hover).text_color(c.text_secondary))
            .child(Icon::Home.size(px(20.)));
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).text_size(px(15.)).truncate().child(self.name.clone()))
            .child(div().text_caption(&style).child(self.note));
        div()
            .id(self.id.clone())
            .aria_label(self.name)
            .relative()
            .flex()
            .items_center()
            .gap(px(14.))
            .p(px(12.))
            .pr(px(16.))
            .rounded(radius)
            .border_1()
            .child(lamp)
            .child(words)
            .when_some(self.on_click, |this, on_click| {
                this.role(Role::Button)
                    .cursor_pointer()
                    .track_focus(&focus.handle)
                    .on_hover(move |over, _, cx| {
                        hovered.update(cx, |hovered, cx| {
                            *hovered = *over;
                            cx.notify();
                        });
                    })
                    .on_click(move |event, window, cx| on_click(event, window, cx))
                    .child(Icon::ChevronRight.size(px(18.)).text_color(c.text_secondary))
                    .children(focus.ring(radius, &style))
            })
            .warm(&self.id, lit, move |this, light| {
                this.bg(blend(c.control, c.glow, light)).border_color(blend(c.card_border, c.glow_border, light))
            })
    }
}

/// In a window narrower than this, the pages need the room more than the names of the places to go do.
const ROOM_FOR_NAMES: Pixels = px(1080.);

/// Whether the navigation only shows icons.
pub fn nav_is_narrow(window: &Window) -> bool {
    window.viewport_size().width < ROOM_FOR_NAMES
}

/// What the navigation takes away from the width of the window.
pub fn nav_width(window: &Window, cx: &App) -> Pixels {
    let metrics = &cx.style().metrics;
    if nav_is_narrow(window) { metrics.nav_narrow } else { metrics.nav_width }
}

/// One place to go in the navigation on the left. Its name is a tooltip when there is only room for the icon.
#[derive(IntoElement)]
pub struct NavItem {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    selected: bool,
    badge: usize,
    on_click: OnClick,
}

impl NavItem {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), icon, label: label.into(), selected: false, badge: 0, on_click: Rc::new(on_click) }
    }

    /// How many new things are there. Nothing is shown for none.
    pub fn badge(mut self, badge: usize) -> Self {
        self.badge = badge;
        self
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
        let narrow = nav_is_narrow(window);
        let name = self.label.clone();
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
            .when(!narrow, |this| this.child(div().flex_1().min_w_0().truncate().child(self.label)))
            .when(narrow, |this| this.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx)))
            .children((self.badge > 0).then(|| {
                // Without words there is only room for it on the corner of the icon.
                div().when(narrow, |this| this.absolute().top(px(1.)).right(px(1.))).child(badge(self.badge, &style))
            }))
            .children(focus.ring(radius, &style))
            .warm(&id, lit, move |this, light| {
                this.text_color(blend(cold, warm, light)).bg(blend(transparent_black(), over, light))
            })
    }
}

/// A small lamp with the number of new things in it.
pub fn badge(count: usize, style: &Style) -> impl IntoElement + use<> {
    let c = &style.colors;
    let count = if count > 99 { "99+".into() } else { count.to_string() };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(20.))
        .h(px(20.))
        .px(px(6.))
        .rounded_full()
        .bg(c.lamp())
        .shadow(vec![BoxShadow::new(px(0.), px(2.), c.accent.opacity(0.35)).blur_radius(px(8.))])
        .text_size(px(11.5))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.on_accent)
        .child(count)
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
