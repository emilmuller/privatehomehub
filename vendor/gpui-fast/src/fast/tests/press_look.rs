//! What can be clicked shows that it is pressed, and only the front one of several things does. See
//! [`crate::fast::press_look`].

use crate::{
    Context, Hsla, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
    ParentElement as _, Pixels, Point, Render, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, VisualTestContext, Window, div, hsla, point, px,
};

const ROW: Hsla = Hsla { h: 0., s: 0., l: 0., a: 0.1 };
const BUTTON: Hsla = Hsla { h: 0.5, s: 1., l: 0.5, a: 1. };

/// A row that can be clicked with a button on it, and a row that says that a press doesn't show.
struct Rows;

impl Render for Rows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let button = div().id("button").size(px(20.)).hover(|this| this.bg(BUTTON)).on_click(|_, _, _| {});
        let row = |id: &'static str| {
            let row = div().id(id).w(px(200.)).h(px(20.)).flex_none();
            row.hover(|this| this.bg(ROW)).on_click(|_, _, _| {})
        };
        div()
            .flex()
            .flex_col()
            .child(row("row").child(button))
            .child(row("still").active(|this| this))
    }
}

fn open(cx: &mut TestAppContext) -> VisualTestContext {
    let window = cx.add_window(|window, _| {
        // Then the frame itself has every look, and not only what comes on the screen.
        window.retained_state.without_looks = true;
        Rows
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx
}

/// The grounds that are drawn while the main button is held there.
fn grounds(at: Point<Pixels>, cx: &mut VisualTestContext) -> Vec<Hsla> {
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    let drawn = cx.update(|window, _| {
        let quads = &window.rendered_frame.scene.quads;
        quads.iter().map(|quad| quad.background.solid).filter(|ground| ground.a > 0.).collect()
    });
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    drawn
}

#[crate::test]
fn a_press_goes_one_step_further_than_the_hover_style(cx: &mut TestAppContext) {
    let mut cx = open(cx);
    assert_eq!(grounds(point(px(100.), px(10.)), &mut cx), [hsla(0., 0., 0., 0.17)]);
}

#[crate::test]
fn a_press_on_a_button_does_not_press_the_row_behind_it(cx: &mut TestAppContext) {
    let mut cx = open(cx);
    assert_eq!(grounds(point(px(10.), px(10.)), &mut cx), [ROW, hsla(0.5, 1., 0.44, 1.)]);
}

#[crate::test]
fn an_empty_active_style_does_not_show_a_press(cx: &mut TestAppContext) {
    let mut cx = open(cx);
    assert_eq!(grounds(point(px(100.), px(30.)), &mut cx), [ROW]);
}
