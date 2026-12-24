//! A dial to turn, for how warm it should be. A mark on it shows how warm it is.

use std::{
    cell::Cell,
    f32::consts::{FRAC_PI_2, TAU},
    rc::Rc,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, App, Bounds, Context, DragMoveEvent, Empty, Hsla, KeyDownEvent, LineCap, MouseButton, PathBuilder,
    PathStyle, Pixels, Point, Role, SharedString, SpringAnimation, StrokeOptions, Window, canvas, div, point, px,
};
use hub_ui::{ActiveStyle, StyledText, motion::TOUCH};

const SIZE: f32 = 212.;
const THICK: f32 = 14.;
/// The dial is open at the bottom by this much of a whole turn.
const OPEN: f32 = 0.25;

type OnTurn = Rc<dyn Fn(f64, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Dial {
    pub id: SharedString,
    pub least: f64,
    pub most: f64,
    pub target: f64,
    /// How it is now.
    pub value: Option<f64>,
    pub color: Hsla,
    /// What stands in the middle: the number, and how things are.
    pub big: SharedString,
    pub small: SharedString,
    pub on_turn: OnTurn,
}

struct Turns(SharedString);

impl Render for Turns {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Where on the dial something is, from 0 at the lower left over the top to 1 at the lower right.
fn share_at(place: Point<Pixels>, bounds: Bounds<Pixels>) -> f32 {
    let away = place - bounds.center();
    // Clockwise from the bottom.
    let turned = (away.y.as_f32().atan2(away.x.as_f32()) - FRAC_PI_2).rem_euclid(TAU) / TAU;
    ((turned - OPEN / 2.) / (1. - OPEN)).clamp(0., 1.)
}

fn angle(share: f32) -> f32 {
    FRAC_PI_2 + TAU * (OPEN / 2. + share * (1. - OPEN))
}

fn at(center: Point<Pixels>, radius: f32, share: f32) -> Point<Pixels> {
    let (y, x) = angle(share).sin_cos();
    center + point(px(radius * x), px(radius * y))
}

fn arc(center: Point<Pixels>, radius: f32, from: f32, to: f32, width: f32, color: Hsla, window: &mut Window) {
    let steps = ((to - from).abs() * 96.).ceil().max(1.) as usize;
    let stroke = StrokeOptions { line_width: width, line_cap: LineCap::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(stroke));
    path.move_to(at(center, radius, from));
    // A path with no length is not drawn at all.
    for step in 1..=steps {
        path.line_to(at(center, radius, from + (to - from).max(0.001) * step as f32 / steps as f32));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl RenderOnce for Dial {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let Self { id, least, most, target, value, color, big, small, on_turn } = self;
        let share = move |value: f64| (((value - least) / (most - least).max(0.001)) as f32).clamp(0., 1.);
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (measured, clicked) = (place.clone(), place);
        let (by_click, by_key, by_drag) = (on_turn.clone(), on_turn.clone(), on_turn);
        let to = move |share: f32| least + (most - least) * f64::from(share);
        let (dragged, held) = (id.clone(), Turns(id.clone()));
        let now = value.map(share);
        let (ground, mark) = (c.subtle_hover, c.text_secondary);
        let drawing = div().absolute().inset_0().with_spring(
            SharedString::from(format!("{id} turn")),
            SpringAnimation::new(TOUCH).to(share(target)),
            move |this, t| {
                let drawn = canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let (center, radius) = (bounds.center(), SIZE / 2. - THICK);
                        let t = t.clamp(0., 1.);
                        arc(center, radius, 0., 1., THICK, ground, window);
                        arc(center, radius, 0., t, THICK, color, window);
                        if let Some(now) = now {
                            arc(center, radius - THICK - 1., now, now, 4., mark, window);
                        }
                        arc(center, radius, t, t, THICK + 9., gpui_kit::white(), window);
                        arc(center, radius, t, t, THICK, color, window);
                    },
                );
                this.child(drawn.size_full())
            },
        );
        div()
            .id(id.clone())
            .role(Role::Slider)
            .aria_label(format!("{big}. {small}"))
            .tab_index(0)
            .relative()
            .flex_none()
            .size(px(SIZE))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                let away = event.position - clicked.get().center();
                // Only on the ring. The number in the middle is there to be read.
                if away.x.as_f32().hypot(away.y.as_f32()) > SIZE / 2. - THICK * 2.5 {
                    by_click(to(share_at(event.position, clicked.get())), window, cx);
                }
            })
            .on_drag(held, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(move |event: &DragMoveEvent<Turns>, window, cx| {
                if event.drag(cx).0 == dragged {
                    by_drag(to(share_at(event.event.position, event.bounds)), window, cx);
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "left" | "down" => -1.,
                    "right" | "up" => 1.,
                    _ => return,
                };
                cx.stop_propagation();
                by_key((target + by * (most - least) / 40.).clamp(least, most), window, cx);
            })
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, (), _, _| {}).absolute().size_full())
            .child(drawing)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(div().heading(&style, px(46.)).child(big))
                    .child(div().text_caption(&style).child(small)),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn it_turns_from_the_lower_left_to_the_lower_right() {
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(200.), px(200.)) };
        let of = |x: f32, y: f32| share_at(point(px(x), px(y)), bounds);
        assert!((of(100., 0.) - 0.5).abs() < 0.001);
        assert_eq!((of(90., 200.), of(110., 200.)), (0., 1.));
        assert!((of(0., 100.) - (0.125 / 0.75)).abs() < 0.001);
        for share in [0.1, 0.5, 0.9] {
            assert!((share_at(at(bounds.center(), 80., share), bounds) - share).abs() < 0.001);
        }
        assert!(angle(0.) > FRAC_PI_2 && angle(1.) < FRAC_PI_2 + TAU);
    }
}
