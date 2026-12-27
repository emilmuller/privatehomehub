use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, FontWeight, Glide, Hsla, MouseButton,
    Pixels, Point, Pose, Role, SharedString, Size, SpringAnimation, TextLayout, TimedTransformation, Transformation,
    Window, black, canvas, div, fill, linear_color_stop, linear_gradient, percentage, point, posed, px, svg,
    transparent_black, white,
};

use crate::{
    ActiveStyle, AppIcon, Icon, Style, StyledText,
    button::OnClick,
    focus::KeyboardFocus,
    frame::TitleSign,
    glass::paper,
    motion::{Late, Lights, USUAL_SPRING, moves_in_lists},
    page::CARD_EDGE,
    people::colors_of,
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
            .when(!self.flush, |this| this.px(CARD_EDGE).py(px(14.)).gap(px(12.)))
            .children(self.children)
    }
}

/// A part of a sheet that leads somewhere, and lights up under the pointer.
#[derive(IntoElement)]
pub struct Tile {
    id: ElementId,
    name: SharedString,
    children: Vec<AnyElement>,
    is_whole: bool,
    on_click: OnClick,
}

impl Tile {
    /// `name` is what a screen reader says.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), name: name.into(), children: Vec::new(), is_whole: false, on_click: Rc::new(on_click) }
    }

    /// For one that is all there is in a [`Card`] that is `flush`, so that all of the card lights up.
    pub fn whole(mut self) -> Self {
        self.is_whole = true;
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
        let c = &style.colors;
        let (radius, [side, above]) = match self.is_whole {
            true => (style.metrics.card_radius, [CARD_EDGE, px(14.)]),
            false => (style.metrics.control_radius, [px(12.), px(8.)]),
        };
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
            .px(side)
            .py(above)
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
    let words = div().flex().min_w_0().items_end().gap(px(10.)).child(name).child(more);
    let words = div().flex().flex_1().min_w_0().items_center().child(words).child(TitleSign);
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

/// The light under the pointer has the corners of the card, where the row touches them.
pub fn edges<E: Styled>(row: E, is_first: bool, is_last: bool, style: &Style) -> E {
    let round = |row: E, is_there: bool, with: fn(E, Pixels) -> E| {
        if is_there { with(row, style.metrics.card_radius) } else { row }
    };
    round(round(row, is_first, |row, radius| row.rounded_t(radius)), is_last, |row, radius| row.rounded_b(radius))
}

/// Something that somebody else made, such as an app or a service, as a rounded tile with its first letter. The same name
/// always gets the same colour. The hub draws no logos of others.
pub fn letter_tile(name: &str, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let (light, deep) = colors_of(name);
    let letter: String = name.chars().find(|c| c.is_alphanumeric()).into_iter().flat_map(char::to_uppercase).collect();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.26)
        .bg(linear_gradient(150., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
        .shadow(vec![BoxShadow::new(px(0.), px(1.), white().opacity(0.35)).inset()])
        .font_family(cx.style().text_font.clone())
        .font_weight(FontWeight::SEMIBOLD)
        .text_as_sign(0.48, size)
        .text_color(white())
        .child(letter)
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
        let opens = self.on_click.is_some();
        let rest = (c.control, transparent_black());
        let lit = if opens { (c.selected, c.selected_border) } else { rest };
        let lamp = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(44.))
            .rounded_full()
            .when(opens, |this| this.bg(c.accent_ground).text_color(c.on_accent))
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
                    .on_click(move |event, window, cx| on_click(event, window, cx))
                    .child(Icon::ChevronRight.size(px(16.)).text_color(c.text_secondary))
                    .children(focus.ring(radius, &style))
            })
            .lights(false, [rest, lit])
    }
}

type OnMenu = Rc<dyn Fn(&mut Window, &mut App)>;

/// Where a [`Launcher`] stands on its bar, and how it is drawn right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// All of what somebody can click, from the lower edge of the bar.
    pub size: Size<Pixels>,
    /// How large the plate with the icon is while nothing has grown, and how far it is above that edge.
    pub plate: Pixels,
    pub under: Pixels,
    /// How many times as large it is now, how many times it gets at most, and how far it is beside and above its place.
    pub scale: f32,
    pub most: f32,
    pub moved: Point<Pixels>,
}

impl Stand {
    /// The tile on which a plate stands is a little larger, and that is what grows.
    const FOOT: f32 = 1.115;
}

/// Something to open: its icon, and how many new things wait there.
#[derive(IntoElement)]
pub struct Launcher {
    id: ElementId,
    icon: Icon,
    name: SharedString,
    stand: Stand,
    waiting: usize,
    dot: f32,
    is_dark: bool,
    on_click: OnClick,
    on_menu: Option<OnMenu>,
}

impl Launcher {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        name: impl Into<SharedString>,
        stand: Stand,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            name: name.into(),
            stand,
            waiting: 0,
            dot: 0.,
            is_dark: false,
            on_click: Rc::new(on_click),
            on_menu: None,
        }
    }

    pub fn waiting(mut self, waiting: usize) -> Self {
        self.waiting = waiting;
        self
    }

    /// With a dot under it, which says that it's open. This is how much of it can be seen, from 0 to 1.
    pub fn dot(mut self, dot: f32) -> Self {
        self.dot = dot;
        self
    }

    /// As dark as while somebody presses it, for as long as its menu is open.
    pub fn dark(mut self, is_dark: bool) -> Self {
        self.is_dark = is_dark;
        self
    }

    /// Called when somebody clicks it with the right button.
    pub fn on_menu(mut self, on_menu: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(on_menu));
        self
    }
}

impl RenderOnce for Launcher {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const DOT: Pixels = px(4.);
        let style = cx.style();
        let c = &style.colors;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let on_click = self.on_click;
        let label = match self.waiting {
            0 => self.name.clone(),
            count => format!("{}, {count} new", self.name).into(),
        };
        let Stand { size, plate, under, scale, most, mut moved } = self.stand;
        let has_grown = (scale - 1.).abs() > 0.001;
        if !has_grown {
            // An icon between two pixels isn't sharp. One that grows is always between some.
            let unit = window.scale_factor();
            moved = moved.map(|length| px((length.as_f32() * unit).round() / unit));
        }
        let aside = (size.width - plate) / 2.;
        let round = plate * AppIcon::ROUND;
        // The number has as many pixels as it gets when its icon is largest. It would be blurry with fewer.
        let larger = if has_grown { most } else { 1. };
        let badge = (self.waiting > 0).then(|| {
            let badge = div().relative().size(plate).child(badge_of(self.waiting, plate, larger, &style));
            let badge = posed("badge", badge).around(point(1., 0.)).at(Pose::REST.scaled(1. / larger), Glide::AtOnce);
            div().absolute().inset_0().child(badge)
        });
        // It gives way at once.
        let dark = black().opacity(0.4);
        let pressed = div()
            .id("pressed")
            .absolute()
            .inset_0()
            .rounded(round)
            .when(self.is_dark, |this| this.bg(dark))
            .group_active(self.name.clone(), |this| this.bg(dark));
        let icon = AppIcon::new(self.icon, plate);
        let plate = div()
            .absolute()
            .left(aside)
            .bottom(under)
            // One that has grown would be blurry with only the pixels of a small one.
            .child(if has_grown { icon.sharp_up_to(plate * most) } else { icon })
            .child(pressed)
            .children(focus.ring(round, &style))
            .children(badge);
        let now = Pose::REST.scaled(scale).moved(moved.x, moved.y);
        let plate = posed("plate", plate).around(point(0.5, Stand::FOOT)).at(now, Glide::AtOnce);
        // It stays on the ground, whatever its icon does.
        let dot = (self.dot > 0.).then(|| {
            let dot = div().absolute().left((size.width - DOT) / 2.).bottom(DOT).size(DOT).rounded_full();
            let beside = Pose::REST.moved(moved.x, px(0.));
            posed("dot", dot.bg(c.text.opacity(0.85 * self.dot))).at(beside, Glide::AtOnce)
        });
        div()
            .id(self.id)
            .group(self.name)
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&focus.handle)
            .relative()
            .flex_none()
            .w(size.width)
            .h(size.height)
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .when_some(self.on_menu, |this, on_menu| {
                this.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    on_menu(window, cx);
                })
            })
            .children(dot)
            .child(plate)
    }
}

/// How many new things there are, in a list.
pub fn badge(count: usize, style: &Style) -> impl IntoElement + use<> {
    number(count, style.colors.accent_ground, style.colors.on_accent, style)
}

/// The same on the icon of an app, over its upper right corner. It is red there, as everywhere else. Two digits fit into
/// the circle, and more of them reach further into the icon, never to what is beside that. It goes into the `relative` box
/// of an icon this large. The sizes are those of macOS.
pub fn icon_badge(count: usize, icon: Pixels, style: &Style) -> impl IntoElement + use<> {
    badge_of(count, icon, 1., style)
}

/// The same with everything on it this many times as large.
fn badge_of(count: usize, icon: Pixels, larger: f32, style: &Style) -> Div {
    let high = (icon * 0.42 + px(2.7)).round().max(px(18.)) * larger;
    // It can be told from an icon of the same color.
    let shadow = BoxShadow::new(px(0.), px(larger), black().opacity(0.25)).blur_radius(px(3. * larger));
    let badge = number(count, style.colors.alert, white(), style);
    let words = style.metrics.fine;
    let badge = badge.text_size(words.size * larger).line_height(words.line * larger);
    let badge = badge.h(high).min_w(high).px(high * 0.175).shadow(vec![shadow]);
    div().absolute().top(icon * larger * -0.13).right(icon * larger * -0.11).child(badge)
}

/// The same for what nobody wants to be reminded of, such as a muted chat.
pub fn quiet_badge(count: usize, style: &Style) -> impl IntoElement + use<> {
    number(count, style.colors.selected, style.colors.text_secondary, style)
}

fn number(count: usize, behind: Hsla, ink: Hsla, style: &Style) -> Div {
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
        .with_spring(
            "fold-arrow",
            SpringAnimation::new(USUAL_SPRING).to(if is_open { DOWN } else { 0. }),
            |this, turn| this.with_transformation(Transformation::rotate(percentage(turn.clamp(0., 1.)))),
        )
        .into_any_element()
}

/// A name and a value, for people who like to know exactly.
pub fn details_row(label: impl Into<SharedString>, value: impl IntoElement, style: &Style) -> impl IntoElement {
    div()
        .flex()
        .gap(px(16.))
        .child(div().flex_none().w(px(112.)).text_caption(style).child(label.into()))
        .child(div().flex_1().min_w_0().text_caption(style).text_color(style.colors.text).child(value))
}

/// A ground of its own for words, as wide as the longest of their lines. The box around words that wrap would be as wide
/// as the room there is. It goes into a `relative` box, before the words.
pub fn behind_lines(words: &TextLayout, centered: bool, color: Hsla) -> impl IntoElement + use<> {
    const BESIDE: Pixels = px(5.);
    let words = words.clone();
    let paint = move |_: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        let Some(lines) = words.line_layout_for_index(0) else { return };
        let whole = &lines.unwrapped_layout;
        let wraps = lines.wrap_boundaries.iter().map(|wrap| whole.runs[wrap.run_ix].glyphs[wrap.glyph_ix].position.x);
        let (mut from, mut widest) = (px(0.), px(0.));
        for to in wraps.chain([whole.width]) {
            widest = widest.max(to - from);
            from = to;
        }
        let mut at = words.bounds();
        if centered {
            at.origin.x += (at.size.width - widest) / 2.;
        }
        at.size.width = widest;
        let at = Bounds::from_corners(at.origin - point(BESIDE, px(0.)), at.bottom_right() + point(BESIDE, px(0.)));
        window.paint_quad(fill(at, color).corner_radii(BESIDE));
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}
