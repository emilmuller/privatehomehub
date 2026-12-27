//! A press belongs to the front one of everything at the pointer that does something with it, also
//! where the window can be dragged. See [`crate::Window::window_control_at_pointer`] and
//! [`crate::InteractiveElement::on_background_mouse_down`].

use std::{cell::Cell, rc::Rc};

use crate::{
    Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton, ParentElement as _,
    Point, Pixels, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    VisualTestContext, Window, WindowControlArea, div, point, px,
};

/// A window that can be dragged anywhere, as some dialogs can, with a few things on it.
struct Dialog {
    clicks: Rc<Cell<usize>>,
    background: Rc<Cell<usize>>,
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (clicks, background) = (self.clicks.clone(), self.background.clone());
        let row = || div().flex_none().w(px(100.)).h(px(20.));
        div()
            .size_full()
            .child(
                div()
                    .id("drag")
                    .absolute()
                    .inset_0()
                    .window_control_area(WindowControlArea::Drag)
                    .on_background_mouse_down(move |_, _, _| background.set(background.get() + 1)),
            )
            .child(
                div()
                    .id("content")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .child(row().id("choice").on_click(move |_, _, _| clicks.set(clicks.get() + 1)))
                    .child(row().id("words").hover(|this| this.opacity(0.5)))
                    .child(row().id("menu").on_mouse_down(MouseButton::Right, |_, _, _| {}))
                    .child(row().id("text").cursor_text())
                    .child(row().id("cover").occlude())
                    .child(row().id("disabled").role(accesskit::Role::Button)),
            )
    }
}

fn open(cx: &mut TestAppContext) -> (VisualTestContext, Rc<Cell<usize>>, Rc<Cell<usize>>) {
    let (clicks, background) = (Rc::<Cell<usize>>::default(), Rc::<Cell<usize>>::default());
    let dialog = Dialog { clicks: clicks.clone(), background: background.clone() };
    let window = cx.add_window(|_, _| dialog);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    (cx, clicks, background)
}

fn row(index: usize) -> Point<Pixels> {
    point(px(50.), px(10. + 20. * index as f32))
}

fn control_at(at: Point<Pixels>, cx: &mut VisualTestContext) -> Option<WindowControlArea> {
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.update(|window, _| window.window_control_at_pointer())
}

#[crate::test]
fn what_takes_a_press_does_not_move_the_window(cx: &mut TestAppContext) {
    let (mut cx, _, _) = open(cx);
    let found: Vec<_> = (0..7).map(|index| control_at(row(index), &mut cx)).collect();
    let drag = Some(WindowControlArea::Drag);
    // A choice, words, words with a menu, text to select, what covers everything, a button that is disabled, and nothing.
    assert_eq!(found, [None, drag, drag, None, None, None, drag]);
}

#[crate::test]
fn the_background_only_gets_presses_that_nothing_in_front_takes(cx: &mut TestAppContext) {
    let (mut cx, clicks, background) = open(cx);
    cx.simulate_click(row(0), Modifiers::default());
    assert_eq!((clicks.get(), background.get()), (1, 0));
    cx.simulate_click(row(1), Modifiers::default());
    assert_eq!((clicks.get(), background.get()), (1, 1));
    cx.simulate_click(row(3), Modifiers::default());
    assert_eq!((clicks.get(), background.get()), (1, 1));
    cx.simulate_click(row(5), Modifiers::default());
    assert_eq!((clicks.get(), background.get()), (1, 1));
    cx.simulate_click(row(6), Modifiers::default());
    assert_eq!((clicks.get(), background.get()), (1, 2));
}
