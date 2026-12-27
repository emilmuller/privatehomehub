//! Tests of [`ScrollHandle::stretch`] and [`ScrollHandle::view_size`]: a long page that only draws what is near. Also of
//! what such a page read before it was painted into the layer of the box that scrolls.

use crate::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, TouchPhase, Window, WindowHandle, div, point, px, rgb,
};

const ROW: f32 = 20.;
const STEP: f32 = 50.;
const ABOVE: f32 = 30.;

struct Page {
    handle: ScrollHandle,
    height: f32,
    rows: Entity<Rows>,
}

/// What is on the page, of which only the part near what is in view is there.
struct Rows {
    handle: ScrollHandle,
    color: Entity<u32>,
    builds: usize,
    /// From where to where it was drawn last.
    drawn: (f32, f32),
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let scroller = div()
            .id("scroller")
            .overflow_y_scroll()
            .track_scroll(&self.handle);
        let scroller = scroller.w(px(200.)).h(px(self.height)).bg(rgb(0xffffff));
        // What scrolls begins below the tools of the page.
        let scroller = scroller.pt(px(ABOVE));
        div().size_full().child(scroller.child(self.rows.clone()))
    }
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = *self.color.read(cx);
        let top = self.handle.stretch(px(STEP)).as_f32();
        let view = self.handle.view_size(cx).height.as_f32();
        let (from, to) = (top - STEP, top + 2. * STEP + view);
        self.builds += 1;
        self.drawn = (from, to);
        let near = (0..200).filter(|row| {
            let y = *row as f32 * ROW;
            y + ROW >= from && y <= to
        });
        div().relative().h(px(200. * ROW)).children(near.map(|row| {
            let place = div().absolute().top(px(row as f32 * ROW));
            place.w_full().h(px(ROW)).bg(rgb(color + row * 0x10))
        }))
    }
}

struct Try {
    window: WindowHandle<Page>,
    handle: ScrollHandle,
    rows: Entity<Rows>,
}

impl Try {
    fn new(cx: &mut TestAppContext) -> Self {
        let handle = ScrollHandle::new();
        let rows = cx.new(|cx| Rows {
            handle: handle.clone(),
            color: cx.new(|_| 0x100000),
            builds: 0,
            drawn: (0., 0.),
        });
        let page = Page {
            handle: handle.clone(),
            height: 100.,
            rows: rows.clone(),
        };
        let this = Self {
            window: cx.add_window(|_, _| page),
            handle,
            rows,
        };
        this.draw(cx);
        this
    }

    /// Draws as many frames as are asked for, one after the other.
    fn draw(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            self.within(cx, |window, cx| {
                for asked in window.next_frame_callbacks.take() {
                    asked(window, cx);
                }
                if window.invalidator.is_dirty() {
                    window.draw(cx).clear(cx);
                }
            });
        }
    }

    fn within<R>(
        &self,
        cx: &mut TestAppContext,
        what: impl FnOnce(&mut Window, &mut crate::App) -> R,
    ) -> R {
        cx.update_window(self.window.into(), |_, window, cx| what(window, cx))
            .unwrap()
    }

    fn wheel(&self, by: f32, cx: &mut TestAppContext) {
        let event = ScrollEvent {
            position: point(px(20.), px(20.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
            modifiers: Default::default(),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        };
        self.within(cx, |window, cx| {
            window.dispatch_event(crate::PlatformInput::Scroll(event), cx);
        });
        self.draw(cx);
    }

    fn looks(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.within(cx, |window, _| {
            crate::fast::layers::verify::drawn(&window.rendered_frame.scene)
        })
    }

    fn has_layer(&self, cx: &mut TestAppContext) -> bool {
        self.within(cx, |window, _| {
            !window.rendered_frame.scene.layers.frames.is_empty()
        })
    }

    fn builds(&self, cx: &mut TestAppContext) -> usize {
        self.rows.read_with(cx, |rows, _| rows.builds)
    }

    fn drawn(&self, cx: &mut TestAppContext) -> (f32, f32) {
        self.rows.read_with(cx, |rows, _| rows.drawn)
    }
}

/// Two that are the same, and only the first draws what scrolls into a layer.
fn with_and_without_layers(cx: &mut TestAppContext) -> [Try; 2] {
    let pages = [Try::new(cx), Try::new(cx)];
    pages[1].within(cx, |window, _| window.set_scroll_layers(false));
    pages
}

#[test]
fn a_page_that_draws_what_is_near_is_built_once_for_each_stretch() {
    let mut cx = TestAppContext::single();
    let [page, plain] = with_and_without_layers(&mut cx);
    let start = page.builds(&mut cx);
    for step in 1..=60 {
        page.wheel(5., &mut cx);
        plain.wheel(5., &mut cx);
        let top = -page.handle.offset().y.as_f32();
        assert_eq!(top, step as f32 * 5.);
        let (from, to) = page.drawn(&mut cx);
        assert!(from <= top && to >= top + 100., "{top} in {from} to {to}");
        assert_eq!(page.has_layer(&mut cx), step > 1, "step {step}");
        assert_eq!(page.looks(&mut cx), plain.looks(&mut cx), "step {step}");
    }
    // It went over six of them. Two more are for the box, which gets its layer when it begins to scroll.
    let builds = page.builds(&mut cx) - start;
    assert!((6..=8).contains(&builds), "{builds} builds for 60 steps");
}

#[test]
fn a_page_in_a_layer_is_built_again_when_something_it_read_changes() {
    let mut cx = TestAppContext::single();
    let pages = with_and_without_layers(&mut cx);
    for step in 0..40 {
        for page in &pages {
            // The first time, the page was built before the box had a layer, and later while it had one.
            if step % 9 == 5 {
                let color = page.rows.read_with(&cx, |rows, _| rows.color.clone());
                color.update(&mut cx, |color, cx| {
                    *color += 0x20000;
                    cx.notify();
                });
            }
            page.wheel(5., &mut cx);
        }
        let [page, plain] = [&pages[0], &pages[1]].map(|page| page.looks(&mut cx));
        assert_eq!(page, plain, "step {step}");
    }
}

#[test]
fn a_page_knows_when_more_of_it_is_in_view() {
    let mut cx = TestAppContext::single();
    let page = Try::new(&mut cx);
    assert_eq!(page.drawn(&mut cx), (-STEP, 100. + 2. * STEP));
    page.window
        .update(&mut cx, |page, _, cx| {
            page.height = 300.;
            cx.notify();
        })
        .unwrap();
    page.draw(&mut cx);
    assert_eq!(page.drawn(&mut cx), (-STEP, 300. + 2. * STEP));
    // Nothing goes on after that.
    let builds = page.builds(&mut cx);
    page.draw(&mut cx);
    assert_eq!(page.builds(&mut cx), builds);
}

/// A step of the wheel is a glide, and its parts are any number of pixels.
#[test]
fn a_layer_is_kept_near_the_ends_of_a_page() {
    let mut cx = TestAppContext::single();
    let page = Try::new(&mut cx);
    let painted = |cx: &mut TestAppContext| {
        page.within(cx, |window, _| {
            let engine = window.layout_engine.as_ref().unwrap();
            engine.retention.stats.layer_frames_repainted
        })
    };
    let there_and_back = [5.3, 1.7, 0.9, 7.1, 3.3, -2.9, -4.7, -0.3, -6.1, -3.7];
    for by in [2.3, 2.9] {
        page.wheel(by, &mut cx);
    }
    let before = painted(&mut cx);
    for by in there_and_back {
        page.wheel(by, &mut cx);
    }
    assert_eq!(painted(&mut cx), before);
}
