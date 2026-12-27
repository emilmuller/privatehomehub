//! Tests of what is drawn again while something is dragged. See
//! `note_dragged` in [`crate::fast::retained`].

use crate::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PlatformInput, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, Window, WindowHandle, div, point,
    px,
};
use std::{cell::Cell, rc::Rc};

struct Dragged;

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(10.)).bg(crate::red())
    }
}

/// Something that can be dropped on, or only looked at.
struct Place {
    takes: bool,
    builds: Rc<Cell<usize>>,
}

impl Render for Place {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let place = div()
            .size(px(100.))
            .bg(crate::black())
            .hover(|style| style.bg(crate::white()));
        match self.takes {
            true => place.drag_over::<Dragged>(|style, _, _, _| style.bg(crate::green())),
            false => place,
        }
    }
}

/// What is dragged from the left, and two places to the right of it.
struct Page {
    places: [Entity<Place>; 2],
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let grip = div()
            .id("grip")
            .size(px(100.))
            .on_drag(Dragged, |_, _, _, cx| cx.new(|_| Dragged));
        div()
            .flex()
            .child(grip)
            .children(self.places.iter().cloned())
    }
}

struct Shown {
    window: WindowHandle<Page>,
    /// How often the one that takes nothing, and the one that does, were built.
    builds: [Rc<Cell<usize>>; 2],
}

impl Shown {
    fn new(cx: &mut TestAppContext) -> Self {
        let builds = [(); 2].map(|()| Rc::new(Cell::new(0)));
        let window = cx.add_window({
            let [plain, takes] = builds.clone();
            move |_, cx| Page {
                places: [(false, plain), (true, takes)]
                    .map(|(takes, builds)| cx.new(|_| Place { takes, builds })),
            }
        });
        let shown = Self { window, builds };
        shown.draw(cx);
        shown
    }

    fn draw(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            window.describe_rendered_frame()
        })
        .unwrap()
    }

    fn send(&self, cx: &mut TestAppContext, event: PlatformInput) -> Vec<String> {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .unwrap();
        self.draw(cx)
    }

    fn move_to(&self, cx: &mut TestAppContext, x: f32) -> Vec<String> {
        let event = MouseMoveEvent {
            position: point(px(x), px(50.)),
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        };
        self.send(cx, PlatformInput::MouseMove(event))
    }

    fn lift(&self, cx: &mut TestAppContext) {
        let event = MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(50.), px(50.)),
            click_count: 1,
            ..Default::default()
        };
        self.send(cx, PlatformInput::MouseDown(event));
        self.move_to(cx, 60.);
        assert!(cx.update(|cx| cx.has_active_drag()));
        // Draws what is dragged for the first time.
        self.move_to(cx, 61.);
    }

    fn let_go(&self, cx: &mut TestAppContext, x: f32) -> Vec<String> {
        let event = MouseUpEvent {
            button: MouseButton::Left,
            position: point(px(x), px(50.)),
            click_count: 1,
            ..Default::default()
        };
        self.send(cx, PlatformInput::MouseUp(event))
    }

    fn builds(&self) -> [usize; 2] {
        [self.builds[0].get(), self.builds[1].get()]
    }
}

#[test]
fn a_drag_builds_nothing_again_that_stays_as_it_is() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    shown.lift(&mut cx);
    let before = shown.builds();
    let frames: Vec<_> = [65., 70., 75.]
        .map(|x| shown.move_to(&mut cx, x))
        .into_iter()
        .collect();
    assert_eq!(shown.builds(), before);
    assert_ne!(frames[0], frames[1], "what is dragged follows the pointer");
    assert_ne!(frames[1], frames[2], "what is dragged follows the pointer");
}

#[test]
fn a_place_to_drop_shows_that_something_is_over_it() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    shown.lift(&mut cx);
    let before = shown.builds();
    shown.move_to(&mut cx, 250.);
    let over = shown.builds();
    assert!(over[1] > before[1], "it is drawn with its drop style");
    shown.move_to(&mut cx, 255.);
    assert_eq!(shown.builds(), over, "it already is");
    shown.move_to(&mut cx, 70.);
    assert!(shown.builds()[1] > over[1], "it is drawn without it");
}

#[test]
fn everything_is_drawn_again_when_a_drag_ends() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    let hovered = shown.move_to(&mut cx, 150.);
    shown.move_to(&mut cx, 50.);
    shown.lift(&mut cx);
    let dragged = shown.move_to(&mut cx, 150.);
    assert_ne!(dragged, hovered, "no hover styles during a drag");
    assert_eq!(shown.let_go(&mut cx, 150.), hovered);
}
