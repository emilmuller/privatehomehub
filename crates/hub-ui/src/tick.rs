use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ElementId, Hsla, Pixels, Role, SharedString, Toggled, Window, div, px};

use crate::{ActiveStyle, Cheer, Icon, Style, cheer, focus::KeyboardFocus};

type OnTick = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A round box to tick, which fills with light, and with a few sparks for whoever ticks it. For things that get done,
/// where a [`switch`](crate::switch) is for what is on or off.
#[derive(IntoElement)]
pub struct Tick {
    id: ElementId,
    label: SharedString,
    on: bool,
    size: Pixels,
    is_square: bool,
    /// Of the edge, of what it fills with, and of the check.
    colors: Option<(Hsla, Hsla, Hsla)>,
    sparks: Option<Hsla>,
    on_change: Option<OnTick>,
}

impl Tick {
    /// `label` is what a screen reader says.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on,
            size: px(20.),
            is_square: false,
            colors: None,
            sparks: None,
            on_change: None,
        }
    }

    /// The plain one of a form, for what somebody only says yes to. Nothing gets done, so there are no sparks.
    pub fn square(mut self) -> Self {
        (self.size, self.is_square) = (CHECK_BOX, true);
        self
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// In the color of the calendar or the list that it belongs to, and `on` is for what is written on that color.
    pub fn color(self, color: Hsla, on: Hsla) -> Self {
        self.colors(color, color, on)
    }

    /// Where the box is pale once it's ticked, the sparks still have all of its color.
    pub fn sparks(mut self, color: Hsla) -> Self {
        self.sparks = Some(color);
        self
    }

    pub fn colors(mut self, edge: Hsla, fill: Hsla, on: Hsla) -> Self {
        self.colors = Some((edge, fill, on));
        self
    }

    pub fn on_change(mut self, on_change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }
}

const CHECK_BOX: Pixels = px(16.);
const CHECK_BOX_CORNER: Pixels = px(4.5);

/// How the square one looks, for a row that is clicked as a whole.
pub(crate) fn check_box(is_on: bool, style: &Style) -> Div {
    let c = &style.colors;
    let mark = div().flex().flex_none().items_center().justify_center().size(CHECK_BOX).rounded(CHECK_BOX_CORNER);
    match is_on {
        true => mark.bg(c.accent_ground).child(Icon::Check.size(CHECK_BOX * 0.65).text_color(c.on_accent)),
        false => mark.bg(c.control_hover),
    }
}

impl RenderOnce for Tick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let (on, size, c) = (self.on, self.size, &style.colors);
        let (edge, light, ink) = self.colors.unwrap_or((c.text_disabled, c.accent_ground, c.on_accent));
        // Small ones have a finer edge, and need less room around them to be easy to hit.
        let (line, room) = if size < px(20.) { (1.5, size * 0.3) } else { (1.6, size * 0.3) };
        let ticked = window.use_keyed_state((self.id.clone(), "ticked"), cx, |_, _| 0_usize);
        let times = if on && !self.is_square { *ticked.read(cx) } else { 0 };
        let corner = if self.is_square { CHECK_BOX_CORNER } else { size / 2. };
        let round = div().relative().flex().items_center().justify_center().size(size).rounded(corner);
        let round = match on {
            _ if self.is_square => check_box(on, &style),
            true => round.bg(light).child(Icon::Check.size(size * 0.65).text_color(ink)),
            false => round.border(px(line)).border_color(edge),
        };
        div()
            .id(self.id)
            .role(Role::CheckBox)
            .aria_label(self.label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .relative()
            .flex_none()
            // Larger than it looks, so that nobody has to aim.
            .p(room)
            .m(-room)
            .rounded(corner + room)
            .track_focus(&focus.handle)
            .when_some(self.on_change, |this, on_change| {
                this.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    ticked.update(cx, |ticked, _| *ticked += usize::from(!on));
                    on_change(!on, window, cx);
                })
            })
            .child(round)
            .children(
                cheer(Cheer::Sparks(self.sparks.unwrap_or(light)), times, size)
                    .map(|sparks| div().absolute().top(room).left(room).child(sparks)),
            )
            .children(focus.ring(corner + room, &style))
    }
}
