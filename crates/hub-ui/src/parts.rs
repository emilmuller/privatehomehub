use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, MouseButton, Pixels, Point,
    Role, SharedString, Transformation, Window, div, percentage, px, svg,
};

use crate::{
    ActiveStyle, Icon, Style, StyledText,
    button::OnClick,
    focus::KeyboardFocus,
    glass::{glow_through, paper},
    motion::{Warm, blend, hovered},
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
            .child(paper(radius))
            .when(!self.flush, |this| this.p(px(18.)).gap(px(12.)))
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

type OnMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

/// Something to open: a large icon with its name under it, and how many new things wait there.
#[derive(IntoElement)]
pub struct Launcher {
    id: ElementId,
    icon: Icon,
    name: SharedString,
    waiting: usize,
    is_open: bool,
    width: Pixels,
    on_click: OnClick,
    on_menu: Option<OnMenu>,
}

impl Launcher {
    pub const WIDTH: Pixels = px(84.);

    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            name: name.into(),
            waiting: 0,
            is_open: false,
            width: Self::WIDTH,
            on_click: Rc::new(on_click),
            on_menu: None,
        }
    }

    pub fn waiting(mut self, waiting: usize) -> Self {
        self.waiting = waiting;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// With a line under it, like on the taskbar.
    pub fn open(mut self, is_open: bool) -> Self {
        self.is_open = is_open;
        self
    }

    /// Called with where somebody clicked with the right button.
    pub fn on_menu(mut self, on_menu: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(on_menu));
        self
    }
}

impl RenderOnce for Launcher {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let on_click = self.on_click;
        let label = match self.waiting {
            0 => self.name.clone(),
            count => format!("{}, {count} new", self.name).into(),
        };
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&focus.handle)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .w(self.width)
            .pt(px(10.))
            .pb(px(9.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .when_some(self.on_menu, |this, on_menu| {
                this.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    on_menu(event.position, window, cx);
                })
            })
            .child(self.icon.size(px(32.)).flex_none().text_color(c.text))
            .child(div().max_w_full().px(px(4.)).truncate().text_caption(&style).text_color(c.text).child(self.name))
            .when(self.is_open, |this| {
                this.child(
                    div()
                        .absolute()
                        .bottom(px(3.))
                        .left(self.width / 2. - px(8.))
                        .w(px(16.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(c.accent),
                )
            })
            .when(self.waiting > 0, |this| {
                this.child(
                    div().absolute().top(px(5.)).left(self.width / 2. + px(6.)).child(badge(self.waiting, &style)),
                )
            })
            .children(focus.ring(style.metrics.control_radius, &style))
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
        .min_w(px(16.))
        .h(px(16.))
        .px(px(4.))
        .rounded_full()
        .bg(c.waiting)
        .text_size(px(10.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.on_waiting)
        .child(count)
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
