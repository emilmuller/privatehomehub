//! Tests of elements that only change their colors while the pointer is over them. See [`crate::fast::hover_look`].

use crate::{
    AnyElement, AppContext as _, Context, Entity, Glide, InteractiveElement as _, IntoElement,
    LookGlides, Modifiers, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, PlatformInput, Render, Rgba, SpringConfig,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, Window, WindowHandle, blue, div,
    green, linear_color_stop, linear_gradient, point, px, red,
    scene::{PaintOperation, Primitive},
    white,
};
use std::{cell::Cell, rc::Rc, time::Duration};

/// Elements of every kind, each 40 wide and next to each other.
const KINDS: usize = 18;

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
        5 => plain
            .bg(green())
            .hover(|style| style.bg(crate::transparent_black())),
        6 => plain
            .opacity(0.5)
            .hover(|style| style.bg(red()).cursor_pointer()),
        7 => plain.bg(red()).hover(|style| {
            let stops = [(red(), 0.), (blue(), 1.)].map(|(color, at)| linear_color_stop(color, at));
            style.bg(linear_gradient(90., stops[0], stops[1]))
        }),
        8 => plain
            .text_color(blue())
            .hover(|style| style.text_color(blue()).bg(red())),
        9 => plain.bg(red()).hover(|style| style.opacity(0.5)),
        10 => plain.hover(|style| style.bg(red()).shadow_md()),
        11 => plain
            .underline()
            .text_color(red())
            .hover(|style| style.text_color(blue()))
            .child("one"),
        // Something in it that only shows with the pointer over all of it, and has a look of its own.
        12 => {
            let inner = div().id("inner").size(px(20.)).bg(blue()).opacity(0.);
            let inner = inner
                .group_hover("group", |style| style.opacity(1.))
                .hover(|style| style.bg(red()));
            return plain.group("group").child(inner).into_any_element();
        }
        13 => plain
            .shadow_sm()
            .bg(green())
            .hover(|style| style.bg(blue()))
            .active(|style| style.bg(red()).opacity(0.7).shadow_lg())
            .on_click(|_, _, _| {}),
        14 => {
            let inner = div()
                .id("inner")
                .size(px(20.))
                .bg(blue())
                .group_active("group", |style| style.bg(red()));
            return plain
                .group("group")
                .on_click(|_, _, _| {})
                .child(inner)
                .into_any_element();
        }
        15 => plain
            .underline()
            .opacity(0.5)
            .text_color(red())
            .hover(|style| style.text_color(blue()).opacity(0.8))
            .active(|style| style.text_color(green()))
            .on_click(|_, _, _| {})
            .child(div().opacity(0.5).child("two"))
            .child(div().text_color(white()).child("three")),
        // This one also changes something that isn't a look.
        16 => plain
            .bg(red())
            .hover(|style| style.bg(blue()).rounded(px(4.))),
        // One in the other, and the inner one covers a part.
        _ => {
            let inner = div()
                .id("inner")
                .size(px(20.))
                .hover(|style| style.bg(blue()));
            return plain
                .hover(|style| style.bg(red()))
                .child(inner)
                .into_any_element();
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
        let cover = div()
            .absolute()
            .left(px(100.))
            .w(px(100.))
            .h(px(20.))
            .occlude();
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
        // All of it has a look as well, and the row is built without it when only the row changes.
        div()
            .id("page")
            .text_color(green())
            .hover(|style| style.opacity(0.9).text_color(blue()))
            .child(div().underline().child("page"))
            .child(self.row.clone())
            .child(div().underline().child("page"))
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
                Page {
                    row: cx.new(|_| Row {
                        builds,
                        is_covered: false,
                    }),
                }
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
        // Upstream finds out while it paints that something came between a view and the pointer, and builds the view again
        // for the next frame.
        for _ in 0..3 {
            cx.update_window(self.window.into(), |_, window, cx| {
                if window.invalidator.is_dirty() {
                    window.draw(cx).clear(cx);
                }
                window.simulate_next_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(self.window.into(), |_, window, _| seen(window))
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
        self.send(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }),
        )
    }
}

impl Shown {
    fn press(&self, cx: &mut TestAppContext, x: f32, y: f32) -> Vec<String> {
        self.move_to(cx, x, y);
        let (button, position) = (MouseButton::Left, point(px(x), px(y)));
        let down = MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        };
        self.send(cx, PlatformInput::MouseDown(down))
    }

    fn let_go(&self, cx: &mut TestAppContext, x: f32, y: f32) -> Vec<String> {
        let (button, position) = (MouseButton::Left, point(px(x), px(y)));
        let up = MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        };
        self.send(cx, PlatformInput::MouseUp(up))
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
            (shadow.color.a > 0.).then(|| format!("shadow {:?} {:?}", shadow.bounds, shadow.color))
        }
        PaintOperation::Primitive(Primitive::Underline(line)) => (line.color.a > 0.)
            .then(|| format!("line {:?} {:?}", line.bounds, Rgba::from(line.color))),
        _ => None,
    });
    operations.collect()
}

fn same(now: &[String], expected: &[String], when: &str) {
    let other = now
        .iter()
        .zip(expected)
        .find(|(now, expected)| now != expected);
    assert!(other.is_none(), "{when}: {other:#?}");
    assert_eq!(now.len(), expected.len(), "{when}");
}

/// How many quads the renderer gets.
fn drawn(cx: &mut TestAppContext, shown: &Shown) -> usize {
    cx.update_window(shown.window.into(), |_, window, _| {
        window.rendered_frame.scene.quads.len()
    })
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
        let (x, y) = ((at >> 16) % (KINDS as u32 * 40 + 40), (at >> 8) % 90);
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
            9 => {
                let [now, expected] = both(&|shown, cx| shown.press(cx, x as f32, y as f32));
                same(&now, &expected, &format!("step {step} pressed at {x}, {y}"));
                both(&|shown, cx| shown.let_go(cx, x as f32, y as f32))
            }
            _ => both(&|shown, cx| shown.move_to(cx, x as f32, y as f32)),
        };
        same(&now, &expected, &format!("step {step} at {x}, {y}"));
        assert_eq!(
            drawn(&mut cx, &shown),
            drawn(&mut cx, &upstream),
            "step {step} at {x}, {y}"
        );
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
        cx.executor().advance_clock(Duration::from_millis(16));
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
            (
                is_drawn,
                quads.first().map_or(0., |quad| quad.background.solid.a),
            )
        })
        .unwrap()
    };
    let to = |x| {
        Some(MouseMoveEvent {
            position: point(px(x), px(5.)),
            ..Default::default()
        })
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

fn gliding() -> LookGlides {
    let spring = Glide::Spring(SpringConfig::new(1400., 75., 1.));
    let slowly = Glide::Curve(Duration::from_millis(200), [0.25, 0.1, 0.25, 1.]);
    LookGlides {
        come: spring,
        leave: spring,
        press: Glide::AtOnce,
        release: slowly,
    }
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
            .look_glides(gliding())
    }
}

#[test]
fn nothing_is_built_again_for_other_looks() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx, false);
    let nowhere = shown.move_to(&mut cx, 5., 90.);
    let before = shown.builds.get();
    for kind in (0..KINDS).filter(|kind| ![14, 16].contains(kind)) {
        let hovered = shown.move_to(&mut cx, kind as f32 * 40. + 5., 31.);
        assert_ne!(hovered, nowhere, "kind {kind} gets another look");
    }
    for kind in [13, 14, 15] {
        let x = kind as f32 * 40. + 5.;
        let hovered = shown.move_to(&mut cx, x, 31.);
        let pressed = shown.press(&mut cx, x, 31.);
        assert_ne!(pressed, hovered, "kind {kind} looks pressed");
        // It only does while the pointer is on it.
        assert_eq!(shown.move_to(&mut cx, 5., 90.), nowhere);
        assert_eq!(shown.move_to(&mut cx, x, 31.), pressed);
        assert_eq!(shown.let_go(&mut cx, x, 31.), hovered);
    }
    assert_eq!(shown.move_to(&mut cx, 5., 90.), nowhere);
    assert_eq!(shown.builds.get(), before);
    // This one also gets round corners.
    shown.move_to(&mut cx, 645., 31.);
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
    let down = MouseDownEvent {
        button,
        position,
        click_count: 1,
        ..Default::default()
    };
    assert_eq!(send(PlatformInput::MouseDown(down)), red().into());
    let up = MouseUpEvent {
        button,
        position,
        click_count: 1,
        ..Default::default()
    };
    assert_eq!(send(PlatformInput::MouseUp(up)), blue().into());
    assert_eq!(send(moved(point(px(90.), px(90.)))), green().into());
}

#[test]
fn a_curve_goes_as_everywhere_else() {
    let ease = [0.25, 0.1, 0.25, 1.];
    for (gone, there) in [
        (0., 0.),
        (0.25, 0.4085),
        (0.5, 0.8024),
        (0.75, 0.9604),
        (1., 1.),
    ] {
        let is = super::super::hover_look::along(ease, gone);
        assert!((is - there).abs() < 0.001, "{is} instead of {there}");
    }
}
