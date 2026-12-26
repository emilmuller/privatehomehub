//! Tests of elements that only change their colors while the pointer is over them. See [`crate::fast::hover_look`].

use crate::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, Modifiers,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    PlatformInput, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext, Window,
    WindowHandle, blue, div, green, linear_color_stop, linear_gradient, point, px, red, white,
    scene::{PaintOperation, Primitive},
};
use std::{cell::Cell, rc::Rc};

/// Elements of every kind, each 40 wide and next to each other.
const KINDS: usize = 12;

fn element(kind: usize) -> AnyElement {
    // Upstream only draws an element with an id again when the pointer comes.
    let plain = div().id(kind).size(px(40.));
    let child = div().size(px(10.)).bg(white());
    let element = match kind {
        0 => plain.hover(|style| style.bg(red())),
        1 => plain.bg(green()).hover(|style| style.bg(red())),
        2 => plain.rounded(px(8.)).hover(|style| style.bg(red())),
        3 => plain.border_1().hover(|style| style.border_color(blue())),
        4 => plain
            .rounded(px(8.))
            .border_2()
            .border_color(green())
            .bg(white())
            .hover(|style| style.border_color(blue()).bg(red())),
        5 => plain.bg(green()).hover(|style| style.bg(crate::transparent_black())),
        6 => plain.opacity(0.5).hover(|style| style.bg(red()).cursor_pointer()),
        7 => plain.bg(red()).hover(|style| {
            let stops = [(red(), 0.), (blue(), 1.)].map(|(color, at)| linear_color_stop(color, at));
            style.bg(linear_gradient(90., stops[0], stops[1]))
        }),
        8 => plain.text_color(blue()).hover(|style| style.text_color(blue()).bg(red())),
        // These also change something that isn't a color.
        9 => plain.bg(red()).hover(|style| style.opacity(0.5)),
        10 => plain.hover(|style| style.bg(red()).shadow_md()),
        // One in the other, and the inner one covers a part.
        _ => {
            let inner = div().id("inner").size(px(20.)).hover(|style| style.bg(blue()));
            return plain.hover(|style| style.bg(red())).child(inner).into_any_element();
        }
    };
    element.child(child).into_any_element()
}

struct Row {
    builds: Rc<Cell<usize>>,
    is_covered: bool,
}

impl Render for Row {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let cover = div().absolute().left(px(100.)).w(px(100.)).h(px(20.)).occlude();
        div()
            .relative()
            .flex()
            .children((0..KINDS).map(element))
            .children(self.is_covered.then_some(cover))
    }
}

struct Page {
    row: Entity<Row>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.row.clone())
    }
}

struct Shown {
    window: WindowHandle<Page>,
    builds: Rc<Cell<usize>>,
}

impl Shown {
    fn new(cx: &mut TestAppContext, without_looks: bool) -> Self {
        let builds = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let builds = builds.clone();
            move |window, cx| {
                window.retained_state.without_looks = without_looks;
                Page { row: cx.new(|_| Row { builds, is_covered: false }) }
            }
        });
        let shown = Self { window, builds };
        // The first one may have been drawn before the window knew how.
        shown.update(cx, |_, window, _| window.refresh());
        shown
    }

    fn update(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&Entity<Row>, &mut Window, &mut crate::App),
    ) -> Vec<String> {
        self.window
            .update(cx, |page, window, cx| change(&page.row.clone(), window, cx))
            .unwrap();
        cx.update_window(self.window.into(), |_, window, cx| {
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
            seen(window)
        })
        .unwrap()
    }

    fn send(&self, cx: &mut TestAppContext, event: PlatformInput) -> Vec<String> {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .unwrap();
        self.update(cx, |_, _, _| {})
    }

    fn move_to(&self, cx: &mut TestAppContext, x: f32, y: f32) -> Vec<String> {
        let position = point(px(x), px(y));
        self.send(cx, PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }))
    }
}

/// What can be seen in the last frame, in the order it was painted.
fn seen(window: &Window) -> Vec<String> {
    let operations = &window.rendered_frame.scene.paint_operations;
    let operations = operations.iter().filter_map(|operation| match operation {
        PaintOperation::Primitive(Primitive::Quad(quad)) => {
            let mut quad = *quad;
            quad.order = 0;
            (!super::super::hover_look::is_invisible(&quad)).then(|| format!("{quad:?}"))
        }
        PaintOperation::Primitive(Primitive::Shadow(shadow)) => {
            Some(format!("shadow {:?}", shadow.bounds))
        }
        _ => None,
    });
    operations.collect()
}

/// How many quads the renderer gets.
fn drawn(cx: &mut TestAppContext, shown: &Shown) -> usize {
    cx.update_window(shown.window.into(), |_, window, _| window.rendered_frame.scene.quads.len())
        .unwrap()
}

#[test]
fn it_looks_as_if_it_was_built_again() {
    let mut cx = TestAppContext::single();
    let [shown, upstream] = [false, true].map(|without| Shown::new(&mut cx, without));
    let mut at = 7_u32;
    for step in 0..400 {
        // Any order of places, some of them outside, and some between the elements and what covers them.
        at = at.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let (x, y) = ((at >> 16) % 520, (at >> 8) % 60);
        let mut both = |act: &dyn Fn(&Shown, &mut TestAppContext) -> Vec<String>| {
            [&shown, &upstream].map(|shown| act(shown, &mut cx))
        };
        let [now, expected] = match step % 10 {
            7 => both(&|shown, cx| {
                shown.update(cx, |row, _, cx| {
                    row.update(cx, |row, cx| {
                        row.is_covered = !row.is_covered;
                        cx.notify();
                    })
                })
            }),
            8 => both(&|shown, cx| {
                shown.send(cx, PlatformInput::MouseExited(MouseExitEvent::default()))
            }),
            _ => both(&|shown, cx| shown.move_to(cx, x as f32, y as f32)),
        };
        assert_eq!(now, expected, "step {step} at {x}, {y}");
        assert_eq!(drawn(&mut cx, &shown), drawn(&mut cx, &upstream), "step {step} at {x}, {y}");
    }
}

#[test]
fn colors_glide_without_anything_being_built() {
    let mut cx = TestAppContext::single();
    let builds = Rc::new(Cell::new(0));
    let window = cx.add_window({
        let builds = builds.clone();
        move |_, _| Gliding { builds }
    });
    let mut frame = |event: Option<MouseMoveEvent>| {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        cx.update_window(window.into(), |_, window, cx| {
            if let Some(event) = event {
                window.dispatch_event(PlatformInput::MouseMove(event), cx);
            }
            window.simulate_next_frame(cx);
            let is_drawn = window.invalidator.is_dirty();
            if is_drawn {
                window.draw(cx).clear(cx);
            }
            let quads = &window.rendered_frame.scene.quads;
            (is_drawn, quads.first().map_or(0., |quad| quad.background.solid.a))
        })
        .unwrap()
    };
    let to = |x| {
        Some(MouseMoveEvent { position: point(px(x), px(5.)), ..Default::default() })
    };
    // The pointer starts in the corner of the window, which is on the button.
    frame(to(90.));
    while frame(None).0 {}
    let before = builds.get();
    let mut last = frame(to(5.)).1;
    assert!(last > 0. && last < 0.5, "it begins at once: {last}");
    let mut frames = 1;
    while let (true, now) = frame(None) {
        assert!(now > last, "from {last} to {now}");
        last = now;
        frames += 1;
    }
    assert_eq!(last, 1.);
    assert!((5..20).contains(&frames), "{frames} frames");
    // Back again halfway, from where it is.
    frame(to(90.));
    let halfway = frame(None).1;
    let turned = frame(to(5.)).1;
    assert!(halfway < 1. && turned > 0.);
    while frame(None).0 {}
    frame(to(90.));
    while frame(None).0 {}
    assert_eq!(frame(None).1, 0.);
    assert_eq!(builds.get(), before);
}

struct Gliding {
    builds: Rc<Cell<usize>>,
}

impl Render for Gliding {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        div()
            .id("button")
            .size(px(40.))
            .hover(|style| style.bg(red()))
            .hover_glides(crate::SpringConfig::new(1400., 75., 1.))
    }
}

#[test]
fn nothing_is_built_again_for_other_colors() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx, false);
    let nowhere = shown.move_to(&mut cx, 5., 50.);
    let before = shown.builds.get();
    for kind in (0..9).chain([11]) {
        let hovered = shown.move_to(&mut cx, kind as f32 * 40. + 5., 5.);
        assert_ne!(hovered, nowhere, "kind {kind} gets other colors");
    }
    assert_eq!(shown.move_to(&mut cx, 5., 50.), nowhere);
    assert_eq!(shown.builds.get(), before);
    // This one also gets a shadow.
    shown.move_to(&mut cx, 405., 5.);
    assert!(shown.builds.get() > before);
}

/// A button that is pressed.
struct Pressed;

impl Render for Pressed {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("button")
            .size(px(40.))
            .bg(green())
            .hover(|style| style.bg(blue()))
            .active(|style| style.bg(red()))
            .on_click(|_, _, _| {})
    }
}

#[test]
fn a_pressed_button_stays_pressed() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| Pressed);
    let mut send = |event| {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
            window.draw(cx).clear(cx);
            window.rendered_frame.scene.quads[0].background
        })
        .unwrap()
    };
    let position = point(px(5.), px(5.));
    let moved = |position| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
            ..Default::default()
        })
    };
    assert_eq!(send(moved(position)), blue().into());
    let button = MouseButton::Left;
    let down = MouseDownEvent { button, position, click_count: 1, ..Default::default() };
    assert_eq!(send(PlatformInput::MouseDown(down)), red().into());
    let up = MouseUpEvent { button, position, click_count: 1, ..Default::default() };
    assert_eq!(send(PlatformInput::MouseUp(up)), blue().into());
    assert_eq!(send(moved(point(px(90.), px(90.)))), green().into());
}
