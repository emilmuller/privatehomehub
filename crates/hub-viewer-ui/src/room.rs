//! What is around something that people look at, and is dark by day too.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Focusable, Hsla, Pixels, RenderImage, SharedString, Window, black, div,
    hsla, linear_color_stop, linear_gradient, point, px, size, transparent_black, white,
};
use hub_ui::{ActiveStyle, Button, Icon, Reachable, StyledText, TitleBar, Tools, motion::mix, window_menu_button};

use crate::filling;

/// How high the row of small pictures at the bottom is.
pub const STRIP: f32 = 68.;
const SMALL: f32 = 42.;
/// In a window narrower than this, such as on a phone, the tools of the [`Bar`] are at the bottom, where a thumb reaches
/// them and the title has room.
pub const NARROW: Pixels = px(700.);
const TOOLS: f32 = 52.;

/// How much of the bottom of this window the tools take. The small pictures are above them.
pub fn foot(window: &Window) -> f32 {
    if window.viewport_size().width < NARROW { TOOLS } else { 0. }
}

pub fn faint(opacity: f32) -> Hsla {
    Hsla { a: opacity, ..white() }
}

/// Between two places on the window.
pub fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, share: f32) -> Bounds<Pixels> {
    let mix = |from: Pixels, to: Pixels| px(mix(from.as_f32(), to.as_f32(), share));
    Bounds::new(
        point(mix(from.origin.x, to.origin.x), mix(from.origin.y, to.origin.y)),
        size(mix(from.size.width, to.size.width), mix(from.size.height, to.size.height)),
    )
}

/// Fills the window behind everything. It takes on the colours of what is looked at: each of the `lights` has a few of
/// them, and how strong it is. `shade` is how dark it is over them, from 0 to 1.
pub fn room(lights: impl IntoIterator<Item = (Arc<RenderImage>, f32)>, shade: f32) -> Div {
    let lights = lights.into_iter().map(|(light, strength)| filling(light, px(0.), 1.25).opacity(0.62 * strength));
    div()
        .absolute()
        .inset_0()
        .bg(hsla(0., 0., 0.05, 1.))
        .children(lights)
        .child(div().absolute().inset_0().bg(Hsla { a: shade, ..black() }))
}

/// Behind the bar while something lies under it. What is written there is white, and so is snow.
pub fn top_shade() -> Div {
    div().absolute().top_0().left_0().right_0().h(px(190.)).bg(linear_gradient(
        180.,
        linear_color_stop(Hsla { a: 0.85, ..black() }, 0.),
        linear_color_stop(transparent_black(), 1.),
    ))
}

/// One of the buttons in the [`Bar`]. A click on the picture behind them does something else. Whoever clicks one with the
/// mouse goes on with the keys of what they look at, such as to the next photo.
pub fn tool<V: Focusable>(
    id: &'static str,
    icon: Icon,
    name: impl Into<SharedString>,
    cx: &Context<V>,
    act: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Button {
    Button::icon_only(id, icon, name).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
        cx.stop_propagation();
        if !event.is_keyboard() {
            window.focus(&this.focus_handle(cx), cx);
        }
        act(this, window, cx);
    }))
}

/// The top of the window: what is in view, and what can be done with it. It moves the window, too.
#[derive(IntoElement, Default)]
pub struct Bar {
    title: SharedString,
    detail: SharedString,
    beside: Option<AnyElement>,
    groups: Vec<Vec<Button>>,
}

impl Bar {
    pub fn new(title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Self {
        Self { title: title.into(), detail: detail.into(), ..Self::default() }
    }

    /// After the detail, such as who can see it.
    pub fn beside(mut self, beside: Option<impl IntoElement>) -> Self {
        self.beside = beside.map(IntoElement::into_any_element);
        self
    }

    /// What belongs together, on one ground.
    pub fn tools(mut self, tools: Vec<Button>) -> Self {
        if !tools.is_empty() {
            self.groups.push(tools);
        }
        self
    }
}

impl RenderOnce for Bar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let corner = window_menu_button(window, cx);
        let groups = self.groups.into_iter().map(|tools| {
            let tools = tools.into_iter().fold(Tools::new(), Tools::tool);
            div().relative().flex_none().child(tools)
        });
        let foot = foot(window);
        let (beside, below) = if foot > 0. { (None, Some(groups)) } else { (Some(groups), None) };
        let about = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .pl(px(6.))
            .child(div().text_strong(&style).truncate().child(self.title))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .overflow_hidden()
                    .text_caption(&style)
                    .text_color(c.text_secondary)
                    .child(div().min_w_0().truncate().child(self.detail))
                    .children(self.beside),
            );
        let bar = TitleBar::new().child(
            div()
                .flex()
                .size_full()
                .items_center()
                .gap(px(8.))
                .pr(px(8.))
                .children(corner.map(|corner| div().relative().occlude().flex_none().child(corner)))
                .child(about)
                .children(beside.into_iter().flatten()),
        );
        let below = below.map(|groups| {
            let row = div().absolute().left_0().right_0().bottom_0().h(px(foot)).pt(px(2.));
            row.flex().justify_center().items_start().gap(px(8.)).children(groups)
        });
        div().size_full().child(bar).children(below)
    }
}

/// The ones around the one in view, as small pictures at the bottom. `along` is where somebody is among them, also between
/// two, and `small` draws one with this radius.
pub fn strip<V: 'static>(
    count: usize,
    along: f32,
    width: f32,
    small: impl Fn(usize, Pixels, &mut Window, &mut App) -> AnyElement,
    turn: fn(&mut V, usize, &mut Context<V>),
    window: &mut Window,
    cx: &mut Context<V>,
) -> Div {
    let step = SMALL + 6.;
    let reach = (width / step / 2.).ceil() as usize + 1;
    let middle = along.round() as usize;
    let range = middle.saturating_sub(reach)..(middle + reach + 1).min(count);
    div().relative().h(px(STRIP)).w_full().overflow_hidden().children(range.map(|n| {
        // The one in view is wider and has some air around it.
        let near = (1. - (n as f32 - along).abs()).clamp(0., 1.);
        let distance = n as f32 - along;
        let left = width / 2. + distance * step - SMALL / 2. + distance.clamp(-1., 1.) * 14.;
        let grow = near * 12.;
        // They come out of the dark at both ends.
        let edge = (left.min(width - left - SMALL) / 90.).clamp(0., 1.);
        div()
            .id(("small", n))
            .announced(format!("{} of {count}", n + 1))
            .absolute()
            .left(px(left - grow / 2.))
            .top(px((STRIP - SMALL - grow) / 2. - 4.))
            .size(px(SMALL + grow))
            .opacity(mix(0.55, 1., near) * edge)
            .hover(|this| this.opacity(1.))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                turn(this, n, cx);
            }))
            .child(small(n, px(10. + near * 3.), window, cx))
    }))
}

/// Buttons at both sides that turn to the one before and the next one, as far as there is one.
pub fn arrows<V: 'static>(
    index: usize,
    count: usize,
    turn: fn(&mut V, usize, &mut Context<V>),
    cx: &mut Context<V>,
) -> Vec<Div> {
    let before = index.checked_sub(1).map(|to| (to, "before", Icon::ChevronLeft, "Previous"));
    let next = Some(index + 1).filter(|to| *to < count).map(|to| (to, "next", Icon::ChevronRight, "Next"));
    let all = [before, next].into_iter().flatten().map(|(to, id, icon, name)| {
        let button = div()
            .id(id)
            .announced(name)
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .size(px(44.))
            .rounded_full()
            .bg(Hsla { a: 0.34, ..black() })
            .hover(|this| this.bg(Hsla { a: 0.66, ..black() }))
            .active(|this| this.bg(Hsla { a: 0.8, ..black() }))
            .child(icon.size(px(20.)).text_color(white()))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                turn(this, to, cx);
            }));
        let place = div().absolute().top(gpui_kit::relative(0.5)).mt(px(-22.));
        if id == "next" { place.right(px(14.)).child(button) } else { place.left(px(14.)).child(button) }
    });
    all.collect()
}
