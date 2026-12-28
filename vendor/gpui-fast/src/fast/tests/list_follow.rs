//! Tests of `fast::list_follow`: a list that follows its end glides there.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use crate::{
    AppContext as _, Context, FollowMode, IntoElement, ListAlignment, ListState,
    ParentElement as _, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext, Window,
    WindowHandle, canvas, div, list, point, px,
};

/// How high the list is.
const HEIGHT: f32 = 200.;
const ROW: f32 = 30.;

struct Chat {
    list: ListState,
    height: f32,
    rows: Rc<RefCell<Vec<f32>>>,
    /// Where the rows were painted in the last frame.
    painted: Rc<RefCell<Vec<(usize, f32)>>>,
    /// How many rows were built.
    built: Rc<Cell<usize>>,
    /// Which row gets two pixels higher in each frame, and says so.
    grows: Rc<Cell<Option<usize>>>,
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (rows, painted, built) = (self.rows.clone(), self.painted.clone(), self.built.clone());
        let grows = self.grows.clone();
        let row = move |ix: usize, window: &mut Window, _: &mut crate::App| {
            if grows.get() == Some(ix) {
                window.grows(px(2.));
            }
            let painted = painted.clone();
            built.set(built.get() + 1);
            canvas(
                |_, _, _| {},
                move |bounds, _, _, _| painted.borrow_mut().push((ix, bounds.top().0)),
            )
            .h(px(rows.borrow()[ix]))
            .w_full()
            .into_any_element()
        };
        div()
            .w(px(100.))
            .h(px(self.height))
            .child(list(self.list.clone(), row).w_full().h_full())
    }
}

struct Test {
    window: WindowHandle<Chat>,
    list: ListState,
    rows: Rc<RefCell<Vec<f32>>>,
    painted: Rc<RefCell<Vec<(usize, f32)>>>,
    built: Rc<Cell<usize>>,
}

impl Test {
    /// A chat with so many rows that is open for a while.
    fn new(count: usize, alignment: ListAlignment, cx: &mut TestAppContext) -> Self {
        let this = Self::just_opened(count, alignment, cx);
        for _ in 0..40 {
            this.frame(cx);
        }
        this
    }

    fn just_opened(count: usize, alignment: ListAlignment, cx: &mut TestAppContext) -> Self {
        let list = ListState::new(count, alignment, px(100.));
        list.set_follow_mode(FollowMode::Tail);
        let rows = Rc::new(RefCell::new(vec![ROW; count]));
        let (painted, built) = (Rc::default(), Rc::default());
        let chat = Chat {
            list: list.clone(),
            height: HEIGHT,
            rows: rows.clone(),
            painted: Rc::clone(&painted),
            built: Rc::clone(&built),
            grows: Rc::default(),
        };
        let window = cx.add_window(|_, _| chat);
        Self {
            window,
            list,
            rows,
            painted,
            built,
        }
    }

    /// The next frame, if there is one.
    fn frame(&self, cx: &mut TestAppContext) -> bool {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(self.window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            let is_drawn = window.invalidator.is_dirty();
            if is_drawn {
                self.painted.borrow_mut().clear();
                window.draw(cx).clear(cx);
            }
            is_drawn
        })
        .unwrap()
    }

    fn change(&self, cx: &mut TestAppContext, change: impl FnOnce(&mut Chat)) {
        self.window
            .update(cx, |chat, _, cx| {
                chat.painted.borrow_mut().clear();
                change(chat);
                cx.notify();
            })
            .unwrap();
    }

    fn say(&self, height: f32, cx: &mut TestAppContext) {
        self.change(cx, |chat| {
            let count = chat.rows.borrow().len();
            chat.rows.borrow_mut().push(height);
            chat.list.splice(count..count, 1);
        });
    }

    /// Where the row lies in the list.
    fn top(&self, row: usize) -> f32 {
        let painted = self.painted.borrow();
        // The list only moves the rows that its layer holds, and doesn't paint them.
        let first = self.list.logical_scroll_top();
        let first = (first.item_ix, -first.offset_in_item.0);
        let (ix, top) = painted
            .iter()
            .copied()
            .min_by_key(|(ix, _)| ix.abs_diff(row))
            .unwrap_or(first);
        let rows = self.rows.borrow();
        if ix <= row {
            top + rows[ix..row].iter().sum::<f32>()
        } else {
            top - rows[row..ix].iter().sum::<f32>()
        }
    }

    /// Where the row lies now, and in each of the frames until nothing moves anymore.
    fn way(&self, row: usize, cx: &mut TestAppContext) -> Vec<f32> {
        let mut way = vec![self.top(row)];
        while self.frame(cx) {
            way.push(self.top(row));
            assert!(way.len() < 200, "{way:?}");
        }
        way.dedup();
        way
    }
}

/// It never turns back, and takes no step that somebody would see as a jump.
fn is_smooth(way: &[f32]) -> bool {
    let whole = (way[0] - way[way.len() - 1]).abs();
    let steps: Vec<f32> = way.windows(2).map(|two| two[0] - two[1]).collect();
    let goes_up = way[0] > way[way.len() - 1];
    steps
        .iter()
        .all(|step| (*step == 0. || (*step > 0.) == goes_up) && step.abs() < whole * 0.2)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.
}

#[gpui::test]
fn what_is_new_moves_the_others_up_evenly(cx: &mut TestAppContext) {
    for alignment in [ListAlignment::Top, ListAlignment::Bottom] {
        let test = Test::new(20, alignment, cx);
        assert_eq!(test.top(19), HEIGHT - ROW);
        test.say(80., cx);
        let way = test.way(19, cx);
        assert!(
            near(way[0], HEIGHT - ROW),
            "it begins where it was: {way:?}"
        );
        assert!(near(way[way.len() - 1], HEIGHT - ROW - 80.), "{way:?}");
        assert!(is_smooth(&way), "{way:?}");
        assert!((10..30).contains(&way.len()), "{} {way:?}", way.len());
        assert!(test.list.is_following_tail());
        // And it does so each time.
        test.say(40., cx);
        test.built.set(0);
        let way = test.way(19, cx);
        assert!(
            near(way[0] - way[way.len() - 1], 40.) && is_smooth(&way),
            "{way:?}"
        );
        // The list shows about eight rows, and only builds them until its layer has them.
        assert!(
            test.built.get() < 8 * way.len() / 2,
            "{} in {}",
            test.built.get(),
            way.len()
        );
    }
}

#[gpui::test]
fn an_answer_that_grows_moves_up_without_a_stop(cx: &mut TestAppContext) {
    let test = Test::new(20, ListAlignment::Top, cx);
    test.say(20., cx);
    let mut way = Vec::new();
    for line in 0..12 {
        for _ in 0..4 {
            test.frame(cx);
            way.push(test.top(19));
        }
        test.change(cx, |chat| {
            chat.rows.borrow_mut()[20] = 40. + line as f32 * 20.;
            chat.list.remeasure_items(20..21);
        });
    }
    way.extend(test.way(19, cx));
    assert!(near(way[way.len() - 1], HEIGHT - 260. - ROW), "{way:?}");
    let steps: Vec<f32> = way.windows(2).map(|two| two[0] - two[1]).collect();
    // Twenty pixels in four frames.
    let on_the_way = &steps[12..44];
    assert!(
        on_the_way.iter().all(|step| (2.5..8.).contains(step)),
        "{steps:?}"
    );
}

#[gpui::test]
fn a_chat_that_does_not_fill_its_place_glides_at_the_bottom(cx: &mut TestAppContext) {
    let test = Test::new(2, ListAlignment::Bottom, cx);
    assert_eq!(test.top(0), HEIGHT - 2. * ROW);
    test.say(50., cx);
    let way = test.way(0, cx);
    assert!(
        near(way[0], HEIGHT - 2. * ROW) && near(way[way.len() - 1], HEIGHT - 2. * ROW - 50.),
        "{way:?}"
    );
    assert!(is_smooth(&way), "{way:?}");
    // The next one fills it, and more.
    test.say(150., cx);
    let way = test.way(0, cx);
    assert!(
        near(way[0] - way[way.len() - 1], 150.) && is_smooth(&way),
        "{way:?}"
    );
}

#[gpui::test]
fn a_chat_at_the_top_only_moves_once_it_is_full(cx: &mut TestAppContext) {
    let test = Test::new(2, ListAlignment::Top, cx);
    test.say(50., cx);
    assert_eq!(test.way(0, cx), [0.]);
    test.say(150., cx);
    let way = test.way(0, cx);
    assert!(
        near(way[0], 0.) && near(way[way.len() - 1], -60.) && is_smooth(&way),
        "{way:?}"
    );
}

#[gpui::test]
fn what_makes_room_in_a_chat_at_the_top_takes_the_free_room_first(cx: &mut TestAppContext) {
    let test = Test::new(5, ListAlignment::Top, cx);
    let free = HEIGHT - 5. * ROW;
    test.change(cx, |chat| {
        chat.rows.borrow_mut().insert(4, 0.);
        chat.list.splice(4..4, 1);
    });
    for frame in 1..=40 {
        test.change(cx, |chat| {
            chat.rows.borrow_mut()[4] += 2.;
            chat.grows.set(Some(4));
        });
        let (top, last) = (test.top(0), test.top(5));
        let height = 2. * frame as f32;
        assert!(near(top, (free - height).min(0.)), "{top} in frame {frame}");
        assert!(
            near(last, (4. * ROW + height).min(HEIGHT - ROW)),
            "{last} in frame {frame}"
        );
        test.frame(cx);
    }
    test.change(cx, |chat| chat.grows.set(None));
    assert!(near(test.top(0), free - 80.));
    // The field below the list gets higher, and there is room for that in a chat that is short.
    let test = Test::new(2, ListAlignment::Top, cx);
    test.change(cx, |chat| chat.height -= 50.);
    assert_eq!(test.way(0, cx), [0.]);
}

#[gpui::test]
fn what_is_taken_away_lets_the_others_down(cx: &mut TestAppContext) {
    for alignment in [ListAlignment::Top, ListAlignment::Bottom] {
        let test = Test::new(20, alignment, cx);
        test.change(cx, |chat| {
            chat.rows.borrow_mut().pop();
            chat.list.splice(19..20, 0);
        });
        let way = test.way(18, cx);
        assert!(
            near(way[0], HEIGHT - 2. * ROW) && near(way[way.len() - 1], HEIGHT - ROW),
            "{way:?}"
        );
        assert!(is_smooth(&way), "{way:?}");
    }
}

#[gpui::test]
fn what_comes_with_the_list_is_there_at_once(cx: &mut TestAppContext) {
    let test = Test::just_opened(20, ListAlignment::Top, cx);
    test.frame(cx);
    test.say(80., cx);
    assert_eq!(test.way(20, cx), [HEIGHT - 80.]);
    // A list that is empty at first is filled at once as well.
    let test = Test::new(0, ListAlignment::Bottom, cx);
    test.change(cx, |chat| {
        *chat.rows.borrow_mut() = vec![ROW; 20];
        chat.list.splice(0..0, 20);
    });
    assert_eq!(test.way(19, cx), [HEIGHT - ROW]);
}

#[gpui::test]
fn rows_stay_with_the_end_of_the_list_when_it_gets_another_height(cx: &mut TestAppContext) {
    for alignment in [ListAlignment::Top, ListAlignment::Bottom] {
        let test = Test::new(20, alignment, cx);
        for height in [150., 230.] {
            test.change(cx, |chat| chat.height = height);
            assert_eq!(test.way(19, cx), [height - ROW]);
        }
        // Also while something new comes.
        test.say(50., cx);
        test.change(cx, |chat| chat.height = 200.);
        let way = test.way(19, cx);
        assert!(
            near(way[0], 200. - ROW) && near(way[way.len() - 1], 150. - ROW),
            "{way:?}"
        );
    }
}

#[gpui::test]
fn what_is_at_the_end_stays_there(cx: &mut TestAppContext) {
    let test = Test::new(20, ListAlignment::Top, cx);
    // Something new comes above the last row, and a row in between gets higher.
    test.change(cx, |chat| {
        chat.rows.borrow_mut().insert(19, 50.);
        chat.list.splice(19..19, 1);
    });
    assert_eq!(test.way(20, cx), [HEIGHT - ROW]);
    test.change(cx, |chat| {
        chat.rows.borrow_mut()[18] = 60.;
        chat.list.remeasure_items(18..19);
    });
    assert_eq!(test.way(20, cx), [HEIGHT - ROW]);
}

#[gpui::test]
fn a_list_goes_along_with_what_makes_room_by_itself(cx: &mut TestAppContext) {
    for alignment in [ListAlignment::Top, ListAlignment::Bottom] {
        let test = Test::new(20, alignment, cx);
        // A new row still glides while the one before it gets higher.
        for (says, ends) in [(false, HEIGHT - ROW), (true, HEIGHT - ROW - 40.)] {
            if says {
                test.say(40., cx);
            }
            let mut way = Vec::new();
            for _ in 0..30 {
                test.change(cx, |chat| {
                    chat.rows.borrow_mut()[19] += 2.;
                    chat.grows.set(Some(19));
                });
                way.push(test.top(19) + test.rows.borrow()[19] - ROW);
                test.frame(cx);
            }
            test.change(cx, |chat| chat.grows.set(None));
            assert!(near(way[29], ends), "{way:?}");
            assert!(
                if says {
                    is_smooth(&way)
                } else {
                    way.iter().all(|at| near(*at, ends))
                },
                "{way:?}"
            );
        }
    }
}

#[gpui::test]
fn whoever_scrolls_up_stops_it(cx: &mut TestAppContext) {
    let test = Test::new(20, ListAlignment::Top, cx);
    test.say(80., cx);
    for _ in 0..5 {
        test.frame(cx);
    }
    let was = test.top(19);
    cx.update_window(test.window.into(), |_, window, cx| {
        let event = ScrollEvent {
            position: point(px(50.), px(50.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(30.))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(crate::PlatformInput::Scroll(event), cx);
    })
    .unwrap();
    let way = test.way(19, cx);
    assert!(way.iter().all(|top| near(*top, was + 30.)), "{was} {way:?}");
    assert!(!test.list.is_following_tail());
}

#[gpui::test]
fn far_from_the_end_it_begins_one_screen_before_it(cx: &mut TestAppContext) {
    let test = Test::new(100, ListAlignment::Bottom, cx);
    test.change(cx, |chat| {
        chat.list.scroll_to(crate::ListOffset {
            item_ix: 10,
            offset_in_item: px(0.),
        });
    });
    assert_eq!(test.way(10, cx), [0.]);
    test.change(cx, |chat| {
        chat.list.set_follow_mode(FollowMode::Tail);
        chat.list.scroll_to_end();
    });
    let way = test.way(99, cx);
    assert!(
        near(way[0], 2. * HEIGHT - ROW) && near(way[way.len() - 1], HEIGHT - ROW),
        "{way:?}"
    );
    assert!(is_smooth(&way), "{way:?}");
}

#[gpui::test]
fn without_motion_it_jumps(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let test = Test::new(20, ListAlignment::Top, cx);
    test.say(80., cx);
    assert_eq!(test.way(20, cx), [HEIGHT - 80.]);
}
