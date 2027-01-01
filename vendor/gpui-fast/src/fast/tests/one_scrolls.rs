//! Tests of what gets a step of the wheel. See [`crate::fast::one_scrolls`].

use crate::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement, ListAlignment, ListState, Modifiers,
    ParentElement as _, Pixels, PlatformInput, Point, Render, ScrollDelta, ScrollEvent, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, Window, WindowHandle, div, list, point, px,
};
use std::time::Duration;

/// In the box, which is 50 high and begins 100 below the top of the page.
const ON_BOX: Point<Pixels> = Point { x: px(50.), y: px(120.) };
const BESIDE_IT: Point<Pixels> = Point { x: px(50.), y: px(20.) };

#[derive(Clone, Copy, PartialEq)]
enum What {
    /// A box that goes up and down.
    Box,
    /// A row that goes sideways.
    Row,
    /// Something that makes something else of the wheel, such as a map.
    Map,
}

#[derive(Clone)]
struct Page {
    what: What,
    page: ScrollHandle,
    chat: Option<ListState>,
    inside: ScrollHandle,
    is_long: bool,
}

fn inside(what: What, handle: &ScrollHandle) -> AnyElement {
    let inside = div().id("inside").flex_none().w(px(100.)).h(px(50.));
    match what {
        What::Box => inside.overflow_y_scroll().track_scroll(handle).child(div().h(px(150.))).into_any_element(),
        What::Row => inside
            .overflow_x_scroll()
            .track_scroll(handle)
            .child(div().w(px(200.)).h(px(10.)))
            .into_any_element(),
        What::Map => inside.on_scroll(|_, _, cx| cx.stop_propagation()).into_any_element(),
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (what, handle) = (self.what, self.inside.clone());
        if let Some(chat) = &self.chat {
            let row = move |index: usize, _: &mut Window, _: &mut App| match index {
                0 => div().pt(px(100.)).child(inside(what, &handle)).into_any_element(),
                _ => div().h(px(100.)).into_any_element(),
            };
            return div().size_full().child(list(chat.clone(), row).size_full());
        }
        let rest = div().flex_none().h(px(if self.is_long { 5000. } else { 10. }));
        let page = div().id("page").size_full().overflow_y_scroll().track_scroll(&self.page).flex().flex_col();
        let page = page.child(div().flex_none().h(px(100.))).child(inside(what, &self.inside)).child(rest);
        div().size_full().child(page)
    }
}

struct Test {
    cx: TestAppContext,
    window: WindowHandle<Page>,
    page: Page,
}

impl Test {
    fn new(what: What, is_chat: bool, is_long: bool) -> Self {
        let mut cx = TestAppContext::single();
        let chat = is_chat.then(|| ListState::new(50, ListAlignment::Top, px(200.)).measure_all());
        let page = Page { what, page: ScrollHandle::new(), chat, inside: ScrollHandle::new(), is_long };
        let window = cx.add_window({
            let page = page.clone();
            move |_, _| page
        });
        let mut test = Self { cx, window, page };
        test.draw();
        test
    }

    fn draw(&mut self) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
    }

    fn event(at: Point<Pixels>, by: f32) -> ScrollEvent {
        ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(by))), ..Default::default() }
    }

    fn give(&mut self, event: ScrollEvent) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_event(PlatformInput::Scroll(event), cx);
            })
            .unwrap();
        self.draw();
    }

    fn wheel(&mut self, at: Point<Pixels>, by: f32) -> [f32; 2] {
        self.give(Self::event(at, by));
        self.at()
    }

    /// The rest of a step, as a glide hands it out.
    fn goes_on(&mut self, at: Point<Pixels>, by: f32) -> [f32; 2] {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.go_on_scrolling(Self::event(at, by), cx);
            })
            .unwrap();
        self.draw();
        self.at()
    }

    fn rest(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
    }

    /// How far the page is, and what is in it.
    fn at(&self) -> [f32; 2] {
        let Page { page, chat, inside, .. } = &self.page;
        let page = chat.as_ref().map_or_else(|| page.offset().y, |chat| chat.scroll_px_offset_for_scrollbar().y);
        let inside = inside.offset();
        [page, inside.x + inside.y].map(|at| -at.as_f32())
    }
}

#[test]
fn a_box_in_a_page_scrolls_on_its_own() {
    for is_chat in [false, true] {
        let mut test = Test::new(What::Box, is_chat, true);
        assert_eq!(test.wheel(ON_BOX, -60.), [0., 60.], "chat: {is_chat}");
        assert_eq!(test.wheel(ON_BOX, -60.), [0., 100.]);
        // At its end, the page doesn't jump away.
        assert_eq!(test.wheel(ON_BOX, -60.), [0., 100.]);
        test.rest(400);
        assert_eq!(test.wheel(ON_BOX, -60.), [0., 100.]);
        // Whoever turns back is still in the box.
        assert_eq!(test.wheel(ON_BOX, 30.), [0., 70.]);
        assert_eq!(test.wheel(ON_BOX, -30.), [0., 100.]);
        // After a rest, the page goes on.
        test.rest(600);
        assert_eq!(test.wheel(ON_BOX, -10.), [10., 100.]);
    }
}

#[test]
fn a_page_does_not_stop_at_a_box() {
    for is_chat in [false, true] {
        let mut test = Test::new(What::Box, is_chat, true);
        assert_eq!(test.wheel(BESIDE_IT, -90.), [90., 0.]);
        // The box is at the pointer now.
        assert_eq!(test.wheel(BESIDE_IT, -10.), [100., 0.]);
        assert_eq!(test.wheel(BESIDE_IT, 5.), [95., 0.]);
        test.rest(600);
        assert_eq!(test.wheel(BESIDE_IT, -10.), [95., 10.]);
    }
}

#[test]
fn what_is_at_the_pointer_gets_the_wheel_once_somebody_goes_there() {
    let mut test = Test::new(What::Box, false, true);
    assert_eq!(test.wheel(ON_BOX, -20.), [0., 20.]);
    assert_eq!(test.wheel(ON_BOX + point(px(5.), px(5.)), -20.), [0., 40.]);
    // The rest of a glide isn't for the page.
    assert_eq!(test.goes_on(BESIDE_IT, -20.), [0., 40.]);
    assert_eq!(test.wheel(BESIDE_IT, -20.), [20., 40.]);
    // Another key means something else.
    let event = Test::event(BESIDE_IT + point(px(0.), px(75.)), -5.);
    test.give(event.clone());
    assert_eq!(test.at(), [20., 45.]);
    test.rest(600);
    test.wheel(BESIDE_IT, -10.);
    assert_eq!(test.at(), [30., 45.]);
}

#[test]
fn a_glide_does_not_keep_the_wheel_for_longer() {
    let mut test = Test::new(What::Box, false, true);
    assert_eq!(test.wheel(ON_BOX, -100.), [0., 100.]);
    for _ in 0..3 {
        test.rest(200);
        assert_eq!(test.goes_on(ON_BOX, -10.), [0., 100.]);
    }
    assert_eq!(test.wheel(ON_BOX, -10.), [10., 100.]);
}

#[test]
fn a_row_goes_sideways_only_if_nothing_goes_down() {
    let mut test = Test::new(What::Row, false, true);
    assert_eq!(test.wheel(ON_BOX, -20.), [20., 0.]);
    test.rest(600);
    let sideways = ScrollDelta::Pixels(point(px(-30.), px(0.)));
    test.give(ScrollEvent { position: ON_BOX, delta: sideways, ..Default::default() });
    assert_eq!(test.at(), [20., 30.]);
    // Also if the page is at its end.
    test.rest(600);
    assert_eq!(test.wheel(ON_BOX, 500.), [0., 30.]);
    test.rest(600);
    assert_eq!(test.wheel(ON_BOX, 20.), [0., 30.]);

    let mut alone = Test::new(What::Row, false, false);
    assert_eq!(alone.wheel(ON_BOX, -20.), [0., 20.]);
}

#[test]
fn what_takes_the_wheel_in_a_page_keeps_it_from_the_page() {
    let mut test = Test::new(What::Map, false, true);
    assert_eq!(test.wheel(ON_BOX, -20.), [0., 0.]);
    // The pointer is beside it, but not for long enough.
    assert_eq!(test.goes_on(ON_BOX - point(px(0.), px(25.)), -20.), [0., 0.]);
    test.rest(600);
    assert_eq!(test.wheel(BESIDE_IT, -90.), [90., 0.]);
    // It came under the pointer while the page went on.
    assert_eq!(test.wheel(BESIDE_IT, -10.), [100., 0.]);
}

#[test]
fn a_step_that_no_hand_made_is_for_what_is_there() {
    let mut test = Test::new(What::Box, false, true);
    assert_eq!(test.wheel(ON_BOX, -20.), [0., 20.]);
    test.cx
        .update_window(test.window.into(), |_, window, cx| {
            window.scroll_alone(Test::event(BESIDE_IT, -5.), cx);
        })
        .unwrap();
    test.draw();
    assert_eq!(test.at(), [5., 20.]);
    assert_eq!(test.wheel(ON_BOX, -20.), [5., 40.]);
    let event = ScrollEvent { modifiers: Modifiers::shift(), ..Test::event(ON_BOX, -100.) };
    test.give(event.clone());
    test.give(event);
    assert_eq!(test.at(), [5., 100.]);
}
