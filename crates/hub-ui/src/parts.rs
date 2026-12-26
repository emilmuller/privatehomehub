use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, MouseButton, Pixels, Point, Role,
    SharedString, Size, SpringAnimation, TimedTransformation, Transformation, Window, div, percentage, px, svg,
};

use crate::{
    ActiveStyle, Icon, Style, StyledText,
    button::OnClick,
    focus::KeyboardFocus,
    glass::paper,
    icon::moving_icon,
    motion::{GLIDE, Late, Warm, blend, hovered, moves_in_lists},
    pt,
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

/// A part of a sheet that leads somewhere, and lights up under the pointer.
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
        let c = &style.colors;
        let radius = style.metrics.control_radius;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let on_click = self.on_click;
        div()
            .id(self.id)
            .role(Role::Link)
            .aria_label(self.name)
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .rounded(radius)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .track_focus(&focus.handle)
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .children(self.children)
            .children(focus.ring(radius, &style))
    }
}

/// What a [`Tile`] says: a picture as large as [`FRONT`], and two lines of words beside it. The first one stands out if it
/// is new. More goes at the other end, such as a [`badge`].
pub fn two_lines(
    front: impl IntoElement,
    big: impl Into<SharedString>,
    small: impl Into<SharedString>,
    is_new: bool,
    cx: &App,
) -> gpui_kit::Div {
    div().flex().items_center().gap(px(12.)).child(front).child(words_below(big, small, is_new, cx).flex_1())
}

/// Only the words of [`two_lines`], for where something stands right after them.
pub fn words_below(
    big: impl Into<SharedString>,
    small: impl Into<SharedString>,
    is_new: bool,
    cx: &App,
) -> gpui_kit::Div {
    let style = cx.style();
    let weight = if is_new { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    div()
        .min_w_0()
        .text_body(&style)
        .child(div().truncate().font_weight(weight).child(big.into()))
        .child(div().truncate().text_color(style.colors.text_secondary).child(small.into()))
}

/// A line in a list: a name, and when something was at the end of it. The name matters more, so the time goes away where
/// there is no room for both, however narrow somebody makes the list.
pub fn name_and_time(name: gpui_kit::Div, time: Option<gpui_kit::Div>, style: &Style) -> gpui_kit::Div {
    // What does not fit wraps to a second line, which nobody sees.
    let line = style.metrics.body.line;
    div()
        .min_w_0()
        .h(line)
        .overflow_hidden()
        .flex()
        .flex_wrap()
        .content_start()
        .justify_between()
        .gap_x(px(8.))
        .child(name.flex_none().h(line).max_w_full().truncate())
        .children(time.map(|time| time.flex_none().h(line).flex().items_center()))
}

/// The name of what is pulled up over Home, with quiet words on the same line and `tools` at the end of it.
pub fn head(
    name: impl Into<SharedString>,
    more: impl Into<SharedString>,
    tools: impl IntoElement,
    cx: &App,
) -> gpui_kit::Div {
    let style = cx.style();
    let more = div()
        .min_w_0()
        .truncate()
        // The two sizes share a baseline.
        .pb(px(3.5))
        .text_body(&style)
        .text_color(style.colors.text_secondary)
        .child(more.into());
    let name = div().flex_none().heading(&style, pt(21.)).child(name.into());
    let words = div().flex().flex_1().min_w_0().items_end().gap(px(10.)).child(name).child(more);
    div().flex().items_center().gap(px(12.)).child(words).child(tools)
}

/// How large the picture is that stands before two lines of words: a face, an icon or a [`plate`].
pub const FRONT: Pixels = px(36.);

/// Room for a picture before two lines of words, with the picture in the middle.
pub fn front(picture: impl IntoElement) -> gpui_kit::Div {
    div().flex().flex_none().items_center().justify_center().size(FRONT).child(picture)
}

/// The same with a colour behind it, for what has no shape of its own beside faces.
pub fn plate(picture: impl IntoElement, color: Hsla) -> gpui_kit::Div {
    front(picture).rounded(FRONT * 0.26).bg(color)
}

/// The picture of a line on Home. All of them are on the same plate, so that they line up whatever they show.
pub fn sign(picture: impl IntoElement, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    // Black on white is stronger than white on black.
    let much = if style.dark || style.on_photo { 0.13 } else { 0.07 };
    plate(picture, style.colors.text.opacity(much))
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
            Tone::Info => (Icon::Info, c.text_secondary, c.control_disabled),
            Tone::Success => (Icon::Success, c.text_secondary, c.control_disabled),
            Tone::Caution => (Icon::Warning, c.waiting_text, c.waiting_background),
            Tone::Critical => (Icon::Error, c.critical, c.critical_background),
        };
        div()
            .id("notice")
            .role(if self.tone == Tone::Critical { Role::Alert } else { Role::Status })
            .aria_label(self.title.clone())
            .flex()
            .w_full()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .rounded(style.metrics.card_radius)
            .bg(background)
            .child(icon.size(px(16.)).mt(px(1.5)).text_color(color))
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

/// Turns until whatever it stands for is done, but only shows up if that takes longer than a moment.
pub fn progress_ring(id: impl Into<ElementId>, size: Pixels, cx: &App) -> impl IntoElement {
    progress_ring_on(id, size, cx.style().colors.accent_text)
}

pub fn progress_ring_on(id: impl Into<ElementId>, size: Pixels, color: Hsla) -> impl IntoElement {
    let id = id.into();
    let turns = TimedTransformation::rotation(Duration::from_millis(900), Transformation::default());
    let ring = svg().path("icons/wait.svg").flex_none().size(size).text_color(color).with_timed_transformation(turns);
    div()
        .flex_none()
        .size(size)
        .child(ring)
        .child(moves_in_lists())
        .late(ElementId::from((id, "late")), |this, t| this.opacity(t))
}

/// A home to go into. Without `on_click` it is only there to be seen.
#[derive(IntoElement)]
pub struct Door {
    id: ElementId,
    name: SharedString,
    note: SharedString,
    icon: Icon,
    on_click: Option<OnClick>,
}

impl Door {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, note: impl Into<SharedString>) -> Self {
        Self { id: id.into(), name: name.into(), note: note.into(), icon: Icon::Home, on_click: None }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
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
            .when(opens, |this| this.bg(c.accent).text_color(c.on_accent))
            .when(!opens, |this| this.bg(c.subtle_hover).text_color(c.text_secondary))
            .child(self.icon.size(px(20.)));
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(self.name.clone()))
            .children((!self.note.is_empty()).then(|| div().text_caption(&style).child(self.note)));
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
                    .track_focus(&focus.handle)
                    .on_hover(move |over, _, cx| {
                        hovered.update(cx, |hovered, cx| {
                            *hovered = *over;
                            cx.notify();
                        });
                    })
                    .on_click(move |event, window, cx| on_click(event, window, cx))
                    .child(Icon::ChevronRight.size(px(16.)).text_color(c.text_secondary))
                    .children(focus.ring(radius, &style))
            })
            .warm(&self.id, lit, move |this, light| {
                this.bg(blend(c.control, c.selected, light)).border_color(blend(
                    c.card_border,
                    c.selected_border,
                    light,
                ))
            })
    }
}

type OnMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type OnPress = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// How large a [`Launcher`] is, and where its icon is right now. Whoever draws it lets the icon move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub size: Size<Pixels>,
    /// How large the icon is while it rests.
    pub icon: Pixels,
    /// 1 while it rests. It grows upward.
    pub scale: f32,
    /// How far above its place it is.
    pub lift: Pixels,
    /// Whether there is room for the name below it.
    pub is_named: bool,
}

/// Something to open: an icon with its name under it, and how many new things wait there.
#[derive(IntoElement)]
pub struct Launcher {
    id: ElementId,
    icon: Icon,
    name: SharedString,
    pose: Pose,
    waiting: usize,
    is_open: bool,
    on_click: OnClick,
    on_menu: Option<OnMenu>,
    on_press: Option<OnPress>,
}

impl Launcher {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        name: impl Into<SharedString>,
        pose: Pose,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            name: name.into(),
            pose,
            waiting: 0,
            is_open: false,
            on_click: Rc::new(on_click),
            on_menu: None,
            on_press: None,
        }
    }

    pub fn waiting(mut self, waiting: usize) -> Self {
        self.waiting = waiting;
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

    /// Called when the button of the mouse goes down on it, and when it is let go wherever that is.
    pub fn on_press(mut self, on_press: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(on_press));
        self
    }
}

impl RenderOnce for Launcher {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        /// Below the icon, and below the name.
        const FOOT: Pixels = px(8.);
        let style = cx.style();
        let c = &style.colors;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let on_click = self.on_click;
        let label = match self.waiting {
            0 => self.name.clone(),
            count => format!("{}, {count} new", self.name).into(),
        };
        let Pose { size, icon, scale, lift, is_named } = self.pose;
        let radius = style.metrics.card_radius;
        let below = if is_named { FOOT + style.metrics.fine.line + px(5.) } else { (size.height - icon) / 2. };
        let now = icon * scale;
        let (left, bottom) = ((size.width - now) / 2., below + lift);
        let badge = (self.waiting > 0).then(|| {
            let right = (size.width + now) / 2.;
            div()
                .absolute()
                .left(right - px(10.))
                .bottom(bottom + now - px(11.))
                .child(icon_badge(self.waiting, &style))
        });
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&focus.handle)
            .relative()
            .flex_none()
            .w(size.width)
            .h(size.height)
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .when_some(self.on_menu, |this, on_menu| {
                this.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    on_menu(event.position, window, cx);
                })
            })
            .when_some(self.on_press, |this, on_press| {
                let (up, out) = (on_press.clone(), on_press.clone());
                this.on_mouse_down(MouseButton::Left, move |_, window, cx| on_press(true, window, cx))
                    .on_mouse_up(MouseButton::Left, move |_, window, cx| up(false, window, cx))
                    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| out(false, window, cx))
            })
            .child(div().absolute().left(left).bottom(bottom).child(moving_icon(self.icon, icon, scale, window, cx)))
            .when(is_named, |this| {
                let name = div().max_w_full().truncate().text_fine(&style).text_color(c.text).child(self.name);
                this.child(div().absolute().left_0().right_0().bottom(FOOT).flex().justify_center().child(name))
            })
            .when(self.is_open, |this| {
                let line = div().w(px(14.)).h(px(3.)).rounded_full().bg(c.accent);
                this.child(div().absolute().left_0().right_0().bottom(px(2.)).flex().justify_center().child(line))
            })
            .children(badge)
            .children(focus.ring(radius, &style))
    }
}

/// How many new things there are, in a list.
pub fn badge(count: usize, style: &Style) -> impl IntoElement + use<> {
    number(count, style.colors.accent, style.colors.on_accent, style)
}

/// The same on the icon of an app, where it is red as everywhere else.
pub fn icon_badge(count: usize, style: &Style) -> impl IntoElement + use<> {
    number(count, style.colors.alert, gpui_kit::white(), style)
}

/// The same for what nobody wants to be reminded of, such as a muted chat.
pub fn quiet_badge(count: usize, style: &Style) -> impl IntoElement + use<> {
    number(count, style.colors.selected, style.colors.text_secondary, style)
}

fn number(count: usize, behind: Hsla, ink: Hsla, style: &Style) -> impl IntoElement + use<> {
    let count = if count > 99 { "99+".into() } else { count.to_string() };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(18.))
        .h(px(18.))
        .px(px(5.))
        .rounded_full()
        .bg(behind)
        .text_fine(style)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .child(count)
}

/// The arrow beside something that unfolds. It points at the words, and down at what is below them once that is open. The
/// row or button around it needs an id.
pub fn fold_arrow(is_open: bool, size: Pixels, cx: &App) -> AnyElement {
    const DOWN: f32 = 0.25;
    svg()
        .path("icons/chevron-right.svg")
        .flex_none()
        .size(size)
        .text_color(cx.style().colors.text_tertiary)
        .with_spring("fold-arrow", SpringAnimation::new(GLIDE).to(if is_open { DOWN } else { 0. }), |this, turn| {
            this.with_transformation(Transformation::rotate(percentage(turn.clamp(0., 1.))))
        })
        .into_any_element()
}

/// A name and a value, for people who like to know exactly.
pub fn details_row(label: impl Into<SharedString>, value: impl Into<SharedString>, style: &Style) -> impl IntoElement {
    div()
        .flex()
        .gap(px(16.))
        .child(div().flex_none().w(px(112.)).text_caption(style).child(label.into()))
        .child(div().flex_1().min_w_0().text_caption(style).text_color(style.colors.text).child(value.into()))
}
