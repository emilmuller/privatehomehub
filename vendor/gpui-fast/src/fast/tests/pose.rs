//! Tests of elements that are shown larger, elsewhere or less clearly than they were laid out. See [`crate::fast::pose`].

use crate::{
    AppContext as _, Bounds, Context, Glide, InteractiveElement as _, IntoElement, MayLeave,
    MouseButton, ParentElement as _, Pose, Render, ScaledPixels, Scene, SpringConfig,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TimedTransformation, Window,
    WindowHandle, anchored, black, deferred, div, point, posed, px, red,
    scene::{PaintOperation, Primitive},
    svg, white,
};
use std::{cell::Cell, rc::Rc, time::Duration};

const EVENLY: Glide = Glide::Curve(Duration::from_millis(160), [0., 0., 1., 1.]);

/// A page with a button, and something that opens above it.
struct Page {
    /// Which part of the page this is.
    part: usize,
    /// Whether there is a line in the list, if there is one.
    list: Option<bool>,
    is_open: bool,
    at: Pose,
    glide: Glide,
    builds: Rc<Cell<usize>>,
    clicks: Rc<Cell<usize>>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let clicks = self.clicks.clone();
        let button = div()
            .absolute()
            .left(px(100.))
            .top(px(100.))
            .size(px(200.))
            .bg(white())
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                clicks.set(clicks.get() + 1)
            });
        let round = div()
            .absolute()
            .left(px(20.))
            .top(px(40.))
            .size(px(40.))
            .rounded(px(10.))
            .overflow_hidden()
            .child(div().size_full().bg(black()));
        let card = div()
            .id("card")
            .w(px(200.))
            .h(px(100.))
            .bg(red())
            .rounded(px(8.))
            .border_2()
            .occlude()
            .hover(|style| style.border_color(black()))
            .child("Words")
            .child(round);
        let card = posed("open", card)
            .at(self.at, self.glide)
            .comes(Pose::AWAY.scaled(0.), EVENLY)
            .goes(Pose::AWAY.scaled(0.), EVENLY)
            .around(point(0., 0.));
        let place = anchored().position(point(px(100.), px(100.))).child(card);
        let part = div().children(self.is_open.then(|| deferred(place)));
        let list = self.list.map(|has_line| {
            let line = posed("line", div().size(px(10.)).bg(red()));
            let line = line.goes_from_within(Pose::AWAY, EVENLY);
            div().id("list").children(has_line.then_some(line))
        });
        div()
            .size_full()
            .child(button)
            .child(posed(("part", self.part), part))
            .children(list)
    }
}

struct Shown {
    window: WindowHandle<Page>,
    builds: Rc<Cell<usize>>,
    clicks: Rc<Cell<usize>>,
}

impl Shown {
    fn new(cx: &mut TestAppContext) -> Self {
        let (builds, clicks) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let page = Page {
            part: 0,
            list: None,
            is_open: false,
            at: Pose::REST,
            glide: EVENLY,
            builds: builds.clone(),
            clicks: clicks.clone(),
        };
        let window = cx.add_window(move |_, _| page);
        let shown = Self {
            window,
            builds,
            clicks,
        };
        while shown.frame(cx).is_drawn {}
        shown
    }

    fn change(&self, cx: &mut TestAppContext, change: impl FnOnce(&mut Page)) {
        self.window
            .update(cx, |page, _, cx| {
                change(page);
                cx.notify();
            })
            .unwrap();
    }

    fn open(&self, cx: &mut TestAppContext, is_open: bool) {
        self.change(cx, |page| page.is_open = is_open);
    }

    /// Draws the next frame, a sixtieth of a second later, if there is one.
    fn frame(&self, cx: &mut TestAppContext) -> Seen {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(self.window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            let is_drawn = window.invalidator.is_dirty();
            if is_drawn {
                window.draw(cx).clear(cx);
            }
            Seen::of(is_drawn, window)
        })
        .unwrap()
    }
}

/// What the renderer gets of the card.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    is_drawn: bool,
    /// Its place in pixels of the screen, and how much of it can be seen.
    card: Option<(Bounds<ScaledPixels>, f32)>,
}

impl Seen {
    fn of(is_drawn: bool, window: &Window) -> Self {
        let is_card = |quad: &&crate::Quad| {
            let color = quad.background.solid;
            (color.h, color.s, color.l) == (red().h, red().s, red().l) && color.a > 0.
        };
        let card = window.rendered_frame.scene.quads.iter().find(is_card);
        Self {
            is_drawn,
            card: card.map(|quad| (quad.bounds, quad.background.solid.a)),
        }
    }

    fn width(&self) -> f32 {
        self.card.map_or(0., |(bounds, _)| bounds.size.width.0)
    }

    fn opacity(&self) -> f32 {
        self.card.map_or(0., |(_, opacity)| opacity)
    }
}

#[test]
fn it_grows_out_of_its_corner_without_being_built_again() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    shown.open(&mut cx, true);
    let first = shown.frame(&mut cx);
    let builds = shown.builds.get();
    let whole = 400.;
    // The frame before this one began with half a step, so that it answers at once.
    assert!((first.width() - whole * 0.15).abs() < 1., "{first:?}");
    let mut last = first;
    for step in 1..9 {
        let now = shown.frame(&mut cx);
        let share = 0.15 + step as f32 * 0.1;
        assert!((now.width() / whole - share).abs() < 0.01, "{now:?}");
        assert!((now.opacity() - share).abs() < 0.01, "{now:?}");
        assert_eq!(now.card.unwrap().0.origin.x.0, 200., "its corner stays");
        last = now;
    }
    assert!(last.is_drawn);
    let there = shown.frame(&mut cx);
    assert_eq!((there.width(), there.opacity()), (whole, 1.));
    assert_eq!(shown.builds.get(), builds, "nothing is built for it");
    assert!(!shown.frame(&mut cx).is_drawn, "it's there");
}

#[test]
fn it_leaves_though_it_is_gone_already() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    let click = |cx: &mut TestAppContext| {
        let cx = &mut crate::VisualTestContext::from_window(shown.window.into(), cx);
        cx.simulate_mouse_down(
            point(px(150.), px(150.)),
            MouseButton::Left,
            Default::default(),
        );
        shown.clicks.get()
    };
    shown.open(&mut cx, true);
    while shown.frame(&mut cx).is_drawn {}
    assert_eq!(click(&mut cx), 0, "the card is above the button");
    shown.open(&mut cx, false);
    let mut last = shown.frame(&mut cx);
    let builds = shown.builds.get();
    assert!(last.width() > 300., "{last:?}");
    assert_eq!(click(&mut cx), 1, "clicks go to what is below at once");
    let mut frames = 1;
    loop {
        let now = shown.frame(&mut cx);
        if now.card.is_none() {
            break;
        }
        assert!(now.width() < last.width() && now.opacity() < last.opacity());
        last = now;
        frames += 1;
    }
    assert_eq!(frames, 9);
    assert_eq!(shown.builds.get(), builds, "nothing is built for it");
    while shown.frame(&mut cx).is_drawn {}
    // Nothing of it is kept.
    cx.update_window(shown.window.into(), |_, window, _| {
        assert_eq!(
            window.rendered_frame.poses.marks.len(),
            2,
            "those of the part"
        );
        let states = window.rendered_frame.element_states.keys();
        assert_eq!(
            states
                .filter(|(id, _)| format!("{id:?}").contains("open"))
                .count(),
            0
        );
    })
    .unwrap();
}

#[test]
fn it_goes_at_once_with_what_it_was_in() {
    let cx = &mut TestAppContext::single();
    let page = Shown::new(cx);
    page.open(cx, true);
    while page.frame(cx).is_drawn {}
    page.change(cx, |page| (page.part, page.is_open) = (1, false));
    assert_eq!(page.frame(cx).card, None);
}

#[test]
fn a_line_only_leaves_a_list_that_stays() {
    let cx = &mut TestAppContext::single();
    let page = Shown::new(cx);
    let mut line_after = |list| {
        page.change(cx, |page| page.list = Some(true));
        while page.frame(cx).is_drawn {}
        page.change(cx, |page| page.list = list);
        page.frame(cx).card
    };
    assert!(line_after(Some(false)).is_some());
    assert_eq!(line_after(None), None);
}

#[test]
fn it_turns_around_where_it_is() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    shown.open(&mut cx, true);
    while shown.frame(&mut cx).is_drawn {}
    shown.open(&mut cx, false);
    let before = [(); 4].map(|_| shown.frame(&mut cx).width());
    shown.open(&mut cx, true);
    let after = shown.frame(&mut cx).width();
    assert!(before[3] < before[2]);
    assert!(after > before[3] && after < before[2], "{before:?} {after}");
    while shown.frame(&mut cx).is_drawn {}
    assert_eq!(shown.frame(&mut cx).width(), 400.);
}

#[test]
fn everything_in_it_goes_along() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    shown.open(&mut cx, true);
    while shown.frame(&mut cx).is_drawn {}
    let painted = |cx: &mut TestAppContext| {
        cx.update_window(shown.window.into(), |_, window, _| {
            let mut found = Vec::new();
            for operation in &window.rendered_frame.scene.paint_operations {
                match operation {
                    PaintOperation::Primitive(Primitive::Quad(quad)) => {
                        found.push((quad.bounds, quad.corner_radii.top_left));
                    }
                    PaintOperation::Primitive(primitive) => {
                        found.push((primitive.clipped_bounds(), ScaledPixels(0.)));
                    }
                    PaintOperation::FastRoundedClip(
                        crate::fast::rounded_clip::ClipOperation::Begin(shape),
                    ) => found.push((shape.bounds, shape.radii.top_left.width)),
                    _ => {}
                }
            }
            (found, window.rendered_frame.scene.describe())
        })
        .unwrap()
    };
    let (rest, all) = painted(&mut cx);
    shown.change(&mut cx, |page| {
        page.at = Pose::REST.scaled(0.5).moved(px(10.), px(20.));
        page.glide = Glide::AtOnce;
    });
    shown.frame(&mut cx);
    let (now, _) = painted(&mut cx);
    assert_eq!(now.len(), rest.len());
    // The corner of the card is at 200 pixels, and the button around it stays.
    assert_eq!(now[0], rest[0]);
    for (now, rest) in now[1..].iter().zip(&rest[1..]) {
        let expected = |at: ScaledPixels, moved: f32| 200. + (at.0 - 200.) * 0.5 + moved;
        let origin = rest.0.origin;
        let close = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{now:?} {rest:?}");
        close(now.0.origin.x.0, expected(origin.x, 20.));
        close(now.0.origin.y.0, expected(origin.y, 40.));
        close(now.0.size.width.0, rest.0.size.width.0 * 0.5);
        close(now.1.0, rest.1.0 * 0.5);
    }
    // And back to exactly what it was.
    shown.change(&mut cx, |page| page.at = Pose::REST);
    shown.frame(&mut cx);
    assert_eq!(painted(&mut cx).1, all);
}

#[test]
fn a_spring_keeps_its_speed() {
    let mut cx = TestAppContext::single();
    let shown = Shown::new(&mut cx);
    let spring = Glide::Spring(SpringConfig::new(400., 30., 1.));
    shown.open(&mut cx, true);
    while shown.frame(&mut cx).is_drawn {}
    shown.change(&mut cx, |page| {
        page.at = Pose::REST.scaled(0.5);
        page.glide = spring;
    });
    let going = [(); 6].map(|_| shown.frame(&mut cx).width());
    shown.change(&mut cx, |page| page.at = Pose::REST);
    // It goes on for a moment before it turns.
    assert!(shown.frame(&mut cx).width() < going[5], "{going:?}");
    while shown.frame(&mut cx).is_drawn {}
    assert_eq!(shown.frame(&mut cx).width(), 400.);
}

/// Two icons that turn, one of them in something with round corners that cuts what is in it.
struct Turning {
    at: Pose,
}

impl Render for Turning {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let turns = TimedTransformation::rotation(Duration::from_secs(1), Default::default());
        let icon = || {
            svg()
                .data(ICON)
                .size(px(16.))
                .text_color(red())
                .with_timed_transformation(turns)
        };
        let round = div().rounded(px(6.)).overflow_hidden().size(px(16.));
        let icons = div().child(icon()).child(round.child(icon()));
        posed("icons", icons)
            .at(self.at, Glide::AtOnce)
            .around(point(0., 0.))
    }
}

const ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="8" height="16"/></svg>"#;

/// The matrices of the icons, wherever they are in the scene.
fn matrices(scene: &Scene) -> Vec<[[f32; 2]; 2]> {
    let own = scene.monochrome_sprites.iter();
    let mut all: Vec<_> = own
        .map(|sprite| sprite.transformation.rotation_scale)
        .collect();
    for frame in scene
        .layers
        .frames
        .iter()
        .filter(|frame| frame.tile_size == 0)
    {
        frame
            .content
            .each_scene(&mut |scene| all.extend(matrices(scene)));
    }
    all
}

#[test]
fn icons_turn_in_round_corners_and_in_poses() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| Turning { at: Pose::REST });
    let turned = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
            window.advance_scene_animations(cx);
            matrices(&window.rendered_frame.scene)
        })
        .unwrap()
    };
    let first = turned(&mut cx);
    let second = turned(&mut cx);
    assert_eq!((first.len(), second.len()), (2, 2));
    assert_eq!(first[0], first[1], "both are as far");
    assert_eq!(second[0], second[1], "both are as far");
    // A quarter of a second is a quarter of a turn.
    assert!(
        (first[0][0][0] - second[0][1][0]).abs() < 0.001,
        "{first:?} {second:?}"
    );
    window
        .update(&mut cx, |view, _, cx| {
            view.at = Pose::REST.scaled(0.5);
            cx.notify();
        })
        .unwrap();
    let third = turned(&mut cx);
    let size = |matrix: [[f32; 2]; 2]| matrix[0][0].hypot(matrix[1][0]);
    for matrix in third {
        assert!((size(matrix) - 0.5).abs() < 0.001, "{matrix:?}");
    }
}

/// Something that gets larger while somebody presses it.
struct Pane {
    clicks: Rc<Cell<usize>>,
    builds: Rc<Cell<usize>>,
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let clicks = self.clicks.clone();
        let button = div().id("button").size(px(100.)).bg(red());
        let button = button.on_click(move |_, _, _| clicks.set(clicks.get() + 1));
        posed("pane", button).swells_when_pressed(px(10.), EVENLY)
    }
}

#[crate::test]
fn it_swells_while_it_is_pressed(cx: &mut TestAppContext) {
    let (clicks, builds) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (counted, built) = (clicks.clone(), builds.clone());
    let window = cx.add_window(move |_, _| Pane {
        clicks: counted,
        builds: built,
    });
    let mut cx = crate::VisualTestContext::from_window(window.into(), cx);
    let width = |cx: &mut crate::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, _| {
            let quads = window.rendered_frame.scene.quads.iter();
            quads
                .map(|quad| quad.bounds.size.width.0)
                .fold(0., f32::max)
                / window.scale_factor()
        })
    };
    let wait = |cx: &mut crate::VisualTestContext| {
        for _ in 0..30 {
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                if window.invalidator.is_dirty() {
                    window.draw(cx).clear(cx);
                }
            });
        }
    };
    let (inside, outside) = (point(px(50.), px(50.)), point(px(300.), px(300.)));
    assert_eq!(width(&mut cx), 100.);
    let built = builds.get();
    cx.simulate_mouse_down(inside, MouseButton::Left, crate::Modifiers::default());
    wait(&mut cx);
    assert_eq!(width(&mut cx), 110.);
    // It only looks pressed while the pointer is on it.
    cx.simulate_mouse_move(outside, MouseButton::Left, crate::Modifiers::default());
    wait(&mut cx);
    assert_eq!(width(&mut cx), 100.);
    cx.simulate_mouse_move(inside, MouseButton::Left, crate::Modifiers::default());
    wait(&mut cx);
    assert_eq!(width(&mut cx), 110.);
    cx.simulate_mouse_up(inside, MouseButton::Left, crate::Modifiers::default());
    wait(&mut cx);
    assert_eq!(width(&mut cx), 100.);
    assert_eq!(clicks.get(), 1);
    assert_eq!(builds.get(), built);
}

/// Two things that say what they are.
struct Named;

impl Render for Named {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let named = |id: &'static str| {
            div()
                .id(id)
                .size(px(100.))
                .tooltip(|_, cx| cx.new(|_| Words).into())
        };
        div().flex().child(named("one")).child(named("two"))
    }
}

struct Words;

impl Render for Words {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(20.)).bg(red())
    }
}

#[test]
fn words_come_after_a_while_and_go_by_themselves() {
    let cx = &mut TestAppContext::single();
    cx.update(|cx| {
        cx.set_tooltip_times(crate::TooltipTimes {
            comes_after: Duration::from_secs(1),
            others_after: Duration::from_millis(100),
            others_within: Duration::from_millis(500),
            goes: EVENLY,
        });
    });
    let window = cx.add_window(|_, _| Named);
    let mut seen_after = |x: f32, wait: u64, presses: bool| {
        cx.update_window(window.into(), |_, window, cx| {
            let position = point(px(x), px(50.));
            let modifiers = crate::Modifiers::default();
            let event = crate::MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers,
            };
            window.dispatch_event(crate::PlatformInput::MouseMove(event), cx);
            if presses {
                let event = crate::MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                };
                window.dispatch_event(crate::PlatformInput::MouseDown(event), cx);
            }
        })
        .unwrap();
        for _ in 0..=wait / 16 {
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                if window.invalidator.is_dirty() {
                    window.draw(cx).clear(cx);
                }
            })
            .unwrap();
        }
        cx.update_window(window.into(), |_, window, _| Seen::of(true, window))
            .unwrap()
            .card
            .map(|(bounds, opacity)| (bounds.origin.x.0 > 200., opacity))
    };
    assert_eq!(seen_after(50., 900, false), None);
    assert_eq!(seen_after(50., 200, false), Some((false, 1.)));
    // Whoever goes on wants to know what the next one is.
    assert!(matches!(seen_after(150., 48, false), Some((false, _))));
    assert_eq!(seen_after(150., 96, false), Some((true, 1.)));
    let (_, opacity) = seen_after(300., 64, false).unwrap();
    assert!(opacity > 0. && opacity < 1., "{opacity}");
    assert_eq!(seen_after(300., 200, false), None);
    assert_eq!(seen_after(50., 1200, false), Some((false, 1.)));
    assert_eq!(seen_after(50., 0, true), None);
}

#[test]
fn a_texture_knows_how_large_it_is_shown() {
    let mut sprite = crate::PolychromeSprite {
        order: 0,
        pad: 7,
        tile: crate::AtlasTile {
            texture_id: crate::AtlasTextureId {
                index: 0,
                kind: crate::AtlasTextureKind::Polychrome,
            },
            tile_id: crate::TileId(0),
            padding: 0,
            bounds: Default::default(),
        },
        grayscale: false.into(),
        opacity: 1.,
        bounds: Default::default(),
        content_mask: Default::default(),
        corner_radii: Default::default(),
    };
    // Its version is there as well, and has nothing to do with that.
    assert_eq!(sprite.scale(), 1.);
    for scale in [0.5, 1.6, 1., 0.25] {
        sprite.set_scale(scale);
        assert!((sprite.scale() - scale).abs() < 0.001);
        assert_eq!(sprite.pad & 0xffff, 7);
    }
}

/// Something that is laid out in another place from one frame to the next.
struct Moved {
    left: f32,
    /// How far away it was, in the frame in which that changes.
    from: Option<f32>,
    builds: Rc<Cell<usize>>,
}

impl Render for Moved {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let item = posed("item", div().size(px(20.)).bg(red())).at(Pose::REST, EVENLY);
        let item = match self.from.take() {
            Some(from) => item.starts(Pose::REST.moved(px(from), px(0.))),
            None => item,
        };
        div()
            .size_full()
            .child(div().absolute().left(px(self.left)).child(item))
    }
}

#[gpui::test]
fn it_goes_from_where_it_was_to_where_it_is_laid_out(cx: &mut TestAppContext) {
    let builds = Rc::new(Cell::new(0));
    let page = Moved {
        left: 0.,
        from: None,
        builds: builds.clone(),
    };
    let window = cx.add_window(move |_, _| page);
    let place =
        |window: &Window| Seen::of(true, window).card.unwrap().0.origin.x.0 / window.scale_factor();
    let frame = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            let is_drawn = window.invalidator.is_dirty();
            if is_drawn {
                window.draw(cx).clear(cx);
            }
            is_drawn.then(|| place(window))
        })
        .unwrap()
    };
    while frame(cx).is_some() {}
    let mut go = |to: f32, from: f32| {
        builds.set(0);
        window
            .update(cx, |page, _, cx| {
                (page.left, page.from) = (to, Some(from - to));
                cx.notify();
            })
            .unwrap();
        let mut places = vec![window.update(cx, |_, window, _| place(window)).unwrap()];
        places.extend(std::iter::from_fn(|| frame(cx)));
        assert_eq!(builds.get(), 1, "only the graphics card moves it");
        places
    };
    // It was drawn at rest before, and does this as often as it is told to.
    for (to, from) in [(300., 0.), (100., 300.)] {
        let places = go(to, from);
        assert!((places[0] - from).abs() < 60., "{places:?}");
        assert!(
            places
                .windows(2)
                .all(|two| (two[1] - to).abs() <= (two[0] - to).abs()),
            "{places:?}"
        );
        assert_eq!(places.last(), Some(&to));
        assert!(places.len() > 8, "{places:?}");
    }
}

/// A line at the lower edge of a list that is 100 high. Only its upper half is in view.
struct Cut {
    from: Option<Pose>,
    clicks: Rc<Cell<usize>>,
}

impl Render for Cut {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        let line = div()
            .size_full()
            .bg(red())
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                clicks.set(clicks.get() + 1)
            });
        let line = posed("line", line)
            .at(Pose::REST, EVENLY)
            .around(point(0., 0.))
            .comes_into_view();
        let line = match self.from.take() {
            Some(from) => line.starts(from),
            None => line,
        };
        let place = div().absolute().top(px(80.)).w(px(100.)).h(px(40.));
        let list = div().relative().size(px(100.)).overflow_hidden();
        list.child(place.child(line))
    }
}

#[gpui::test]
fn all_of_it_is_seen_on_its_way_to_the_edge(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let page = Cut {
        from: None,
        clicks: clicks.clone(),
    };
    let window = cx.add_window(move |_, _| page);
    // From where to where it is seen, and where it would go on.
    let seen = |window: &Window| {
        let quads = &window.rendered_frame.scene.quads;
        let line = quads
            .iter()
            .find(|quad| quad.background.solid.s > 0.)
            .unwrap();
        let scale = window.scale_factor();
        let (at, shown) = (
            line.bounds,
            line.bounds.intersect(&line.content_mask.bounds),
        );
        [shown.top().0, shown.bottom().0, at.bottom().0].map(|y| (y / scale).round())
    };
    let frame = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
            seen(window)
        })
        .unwrap()
    };
    assert_eq!(frame(cx), [80., 100., 120.]);
    let mut go = |from: Pose| {
        window
            .update(cx, |page, _, cx| {
                page.from = Some(from);
                cx.notify();
            })
            .unwrap();
        let mut all = vec![window.update(cx, |_, window, _| seen(window)).unwrap()];
        all.extend((0..14).map(|_| frame(cx)));
        all
    };
    // Higher up, it is whole. It is never seen outside of the list, also not once it is there.
    for all in [
        go(Pose::REST.moved(px(0.), px(-60.))),
        go(Pose::REST.scaled(0.4)),
    ] {
        assert!(all[0][1] == all[0][2] && all[0][1] < 100., "{all:?}");
        for [_, bottom, end] in &all {
            assert_eq!(*bottom, end.min(100.), "{all:?}");
        }
        assert_eq!(all.last(), Some(&[80., 100., 120.]));
    }
    // What is below the list can't be hit, though it was painted there.
    let mut press = |y: f32| {
        let mut cx = crate::VisualTestContext::from_window(window.into(), cx);
        cx.simulate_mouse_down(point(px(50.), px(y)), MouseButton::Left, Default::default());
        cx.simulate_mouse_up(point(px(50.), px(y)), MouseButton::Left, Default::default());
        clicks.take()
    };
    assert_eq!([press(90.), press(110.)], [1, 0]);
}

/// A page with a line that is taken away, and says whether that line may leave in its own way.
struct Letting {
    has_line: bool,
    has_page: bool,
    allows: Option<bool>,
    may_leave: MayLeave,
}

impl Render for Letting {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(allows) = self.allows {
            self.may_leave.set(allows, window);
        }
        let line = posed("line", div().size(px(10.)).bg(red()));
        let line = line.goes_if(&self.may_leave, Pose::AWAY, EVENLY);
        let page = div().children(self.has_line.then_some(line));
        div().size_full().children(self.has_page.then_some(page))
    }
}

#[gpui::test]
fn a_page_says_what_may_leave(cx: &mut TestAppContext) {
    // What the page says when its line goes, whether the page goes as well, and whether one sees the line leave.
    for (allows, page_stays, is_seen) in [
        (Some(true), true, true),
        (Some(false), true, false),
        (None, false, false),
    ] {
        let window = cx.add_window(|_, _| Letting {
            has_line: true,
            has_page: true,
            allows: Some(true),
            may_leave: MayLeave::default(),
        });
        let frame = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.update_window(window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                let is_drawn = window.invalidator.is_dirty();
                if is_drawn {
                    window.draw(cx).clear(cx);
                }
                Seen::of(is_drawn, window)
            })
            .unwrap()
        };
        while frame(cx).is_drawn {}
        window
            .update(cx, |page, _, cx| {
                (page.has_line, page.has_page, page.allows) = (false, page_stays, allows);
                cx.notify();
            })
            .unwrap();
        let seen: Vec<f32> = (0..14).map(|_| frame(cx).opacity()).collect();
        assert_eq!(seen[1] > 0. && seen[1] < 1., is_seen, "{allows:?} {seen:?}");
        assert_eq!(seen.last(), Some(&0.), "{seen:?}");
    }
}
