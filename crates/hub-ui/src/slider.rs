//! Between little and much: how bright a lamp is, or how loud the music.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, DragMoveEvent, ElementId, Empty, Hsla, KeyDownEvent, MouseButton, Pixels, Role, SharedString,
    Window, black, canvas, div, linear_color_stop, linear_gradient, px, relative, white,
};

use crate::{ActiveStyle, Style, StyledText, focus::KeyboardFocus};

const HIGH: f32 = 30.;
const KNOB: f32 = 22.;

type OnSlide = Rc<dyn Fn(f32, &mut Window, &mut App)>;

enum Look {
    /// Filled from the left with one color.
    Filled(Option<Hsla>),
    /// The colors that there are to choose from, with a knob on the chosen one.
    Between(Vec<Hsla>),
}

/// A thick line to drag along, or to click anywhere in. The arrow keys move it too. `share` goes from 0 to 1.
///
/// It calls `on_slide` for every place on the way, so that whatever it is about follows at once.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    name: SharedString,
    words: Option<SharedString>,
    share: f32,
    look: Look,
    on_slide: OnSlide,
}

impl Slider {
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        share: f32,
        on_slide: impl Fn(f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        let share = share.clamp(0., 1.);
        Self {
            id: id.into(),
            name: name.into(),
            words: None,
            share,
            look: Look::Filled(None),
            on_slide: Rc::new(on_slide),
        }
    }

    /// What it stands at, such as `60%`.
    pub fn words(mut self, words: impl Into<SharedString>) -> Self {
        self.words = Some(words.into());
        self
    }

    /// Filled with this instead of the accent color.
    pub fn color(mut self, color: Hsla) -> Self {
        self.look = Look::Filled(Some(color));
        self
    }

    /// Shows what there is to choose from, evenly spread from left to right.
    pub fn between(mut self, colors: Vec<Hsla>) -> Self {
        self.look = Look::Between(colors);
        self
    }
}

struct Slides(ElementId);

/// So that nothing is shown under the pointer.
impl Render for Slides {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Where in the line the pointer is. The middle of the knob gets as far as the ends of the line let it.
fn share_at(x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let room = (bounds.size.width.as_f32() - HIGH).max(1.);
    (((x - bounds.left()).as_f32() - HIGH / 2.) / room).clamp(0., 1.)
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let Self { id, name, words, share, look, on_slide } = self;
        let focus = KeyboardFocus::of(&id, window, cx);
        let place = ElementId::from((id.clone(), "place"));
        let place = window.use_keyed_state(place, cx, |_, _| Rc::new(Cell::new(Bounds::default()))).read(cx).clone();
        let (measured, clicked) = (place.clone(), place);
        let (by_click, by_key, by_drag) = (on_slide.clone(), on_slide.clone(), on_slide);
        let dragged = id.clone();
        let line = div()
            .id(id.clone())
            .role(Role::Slider)
            .aria_label(name.clone())
            .relative()
            .w_full()
            .h(px(HIGH))
            .rounded_full()
            .cursor_pointer()
            .track_focus(&focus.handle)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                by_click(share_at(event.position.x, clicked.get()), window, cx);
            })
            .on_drag(Slides(id.clone()), |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(move |event: &DragMoveEvent<Slides>, window, cx| {
                if event.drag(cx).0 == dragged {
                    by_drag(share_at(event.event.position.x, event.bounds), window, cx);
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let step = match event.keystroke.key.as_str() {
                    "left" | "down" => -0.05,
                    "right" | "up" => 0.05,
                    _ => return,
                };
                cx.stop_propagation();
                by_key((share + step).clamp(0., 1.), window, cx);
            })
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, (), _, _| {}).absolute().size_full())
            .child(track(&look, share, &style))
            .children(focus.ring(px(HIGH / 2.), &style));
        let heading = div()
            .flex()
            .justify_between()
            .gap(px(12.))
            .text_caption(&style)
            .child(div().min_w_0().truncate().child(name))
            .children(words.map(|words| div().flex_none().text_color(c.text).child(words)));
        div().flex().flex_col().gap(px(6.)).w_full().child(heading).child(line)
    }
}

fn track(look: &Look, share: f32, style: &Style) -> impl IntoElement + use<> {
    let c = &style.colors;
    let line = div().relative().size_full().rounded_full().overflow_hidden();
    // The knob stays inside of the line, so its middle has less room than the line has.
    let inside = div().absolute().top_0().bottom_0().left(px(HIGH / 2.)).right(px(HIGH / 2.));
    let knob = |size: f32| {
        div()
            .absolute()
            .left(relative(share))
            .ml(px(-size / 2.))
            .top(px((HIGH - size) / 2.))
            .size(px(size))
            .rounded_full()
            .bg(white())
            .shadow_sm()
    };
    match look {
        Look::Filled(color) => {
            let color = color.unwrap_or(c.accent);
            let end =
                div().absolute().inset_0().child(
                    // From the edge of the line to the far side of the knob.
                    inside.child(
                        div().absolute().top_0().bottom_0().left(px(-HIGH / 2.)).w(relative(share)).pr(px(0.)).child(
                            div().absolute().top_0().bottom_0().left_0().right(px(-HIGH)).rounded_full().bg(color),
                        ),
                    ),
                );
            line.bg(c.subtle_hover)
                .child(end)
                .child(div().absolute().top_0().bottom_0().left(px(HIGH / 2.)).right(px(HIGH / 2.)).child(knob(KNOB)))
        }
        Look::Between(colors) => {
            let parts = colors.windows(2).map(|pair| {
                let (from, to) = (linear_color_stop(pair[0], 0.), linear_color_stop(pair[1], 1.));
                div().flex_1().h_full().bg(linear_gradient(90., from, to))
            });
            line.child(div().absolute().inset_0().flex().rounded_full().overflow_hidden().children(parts))
                .child(inside.child(knob(KNOB + 2.).border_1().border_color(black().opacity(0.12))))
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, size};

    use super::*;

    #[test]
    fn the_ends_can_be_reached() {
        let bounds = Bounds { origin: point(px(100.), px(0.)), size: size(px(230.), px(HIGH)) };
        assert_eq!(share_at(px(100.), bounds), 0.);
        assert_eq!(share_at(px(215.), bounds), 0.5);
        assert_eq!(share_at(px(329.), bounds), 1.);
        // Before it was drawn, nothing is known.
        assert!(share_at(px(50.), Bounds::default()).is_finite());
    }
}
