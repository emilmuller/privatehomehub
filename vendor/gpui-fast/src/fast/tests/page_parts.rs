//! Tests of [`Entity::draw`], [`Entity::aside`] and [`Window::with_surroundings`]: views that show a part of what another
//! entity holds, inside of something else.

use crate::{
    AnyElement, App, AppContext as _, Bounds, Context, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels, Render, Styled as _,
    TestAppContext, WeakEntity, Window, div, px, uniform_list,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Page {
    parts: Vec<Entity<Part>>,
    drawn: [Rc<Cell<usize>>; 2],
    builds: Rc<Cell<usize>>,
    rows: usize,
}

struct Part {
    page: WeakEntity<Page>,
    index: usize,
}

impl Render for Part {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let index = self.index;
        self.page.upgrade().unwrap().draw(cx, |page, cx| {
            page.drawn[index].set(page.drawn[index].get() + 1);
            // Its rows are drawn with the page too.
            let rows = cx.processor(|_: &mut Page, range: std::ops::Range<usize>, _, _| {
                range.map(|_| div().h(px(10.))).collect()
            });
            div().size(px(100.)).child(uniform_list(("rows", index), page.rows, rows).size_full())
        })
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        div().flex().children(self.parts.iter().cloned())
    }
}

#[test]
fn a_part_is_built_on_its_own() {
    let mut cx = TestAppContext::single();
    let [first, second, whole] = [(); 3].map(|()| Rc::new(Cell::new(0)));
    let drawn = [first.clone(), second.clone()];
    let window = cx.add_window({
        let builds = whole.clone();
        move |_, cx| {
            let page = cx.weak_entity();
            let part = |index| {
                let page = page.clone();
                cx.new(|_| Part { page, index })
            };
            Page { parts: [0, 1].map(part).into(), drawn, builds, rows: 3 }
        }
    });
    let counts = || [first.get(), second.get(), whole.get()];
    let draw = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
        })
        .unwrap();
    };
    draw(&mut cx);
    let start = counts();
    for step in 1..4 {
        // As something that moves in it does.
        window.update(&mut cx, |page, _, cx| page.parts[0].update(cx, |_, cx| cx.notify())).unwrap();
        draw(&mut cx);
        assert_eq!(counts(), [start[0] + step, start[1], start[2]]);
    }
    let before = counts();
    window
        .update(&mut cx, |page, _, cx| {
            page.rows = 5;
            cx.notify();
        })
        .unwrap();
    draw(&mut cx);
    assert_eq!(counts(), before.map(|count| count + 1), "all of them show the page");
    draw(&mut cx);
    assert_eq!(counts(), before.map(|count| count + 1));
}

/// What many views share, and how often each was built.
struct Store(Vec<usize>);

struct Taker {
    store: Entity<Store>,
    index: usize,
    builds: Rc<Cell<usize>>,
}

impl Render for Taker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let index = self.index;
        // It also writes to it, such as when something was used last.
        let high = self.store.aside(cx, |store, _| {
            store.0[index] += 1;
            store.0[index]
        });
        // Always as large, because a view that moves is drawn again.
        div().size(px(20.)).child(high.to_string())
    }
}

struct Takers(Vec<Entity<Taker>>);

impl Render for Takers {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().flex().children(self.0.iter().cloned())
    }
}

#[test]
fn taking_something_aside_is_no_reason_to_be_built_again() {
    let mut cx = TestAppContext::single();
    let store = cx.update(|cx| cx.new(|_| Store(vec![0; 3])));
    let builds: Vec<Rc<Cell<usize>>> = (0..3).map(|_| Rc::default()).collect();
    let window = cx.add_window({
        let (store, builds) = (store.clone(), builds.clone());
        move |_, cx| {
            let takers = builds.into_iter().enumerate().map(|(index, builds)| {
                let store = store.clone();
                cx.new(|_| Taker { store, index, builds })
            });
            Takers(takers.collect())
        }
    });
    let counts = || builds.iter().map(|builds| builds.get()).collect::<Vec<_>>();
    let mut change = |change: &dyn Fn(&mut Takers, &mut Context<Takers>)| {
        window.update(&mut cx, |takers, _, cx| change(takers, cx)).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
        })
        .unwrap();
        counts()
    };
    let start = change(&|_, _| {});
    // The store changes, but nobody who took something out of it is told so.
    let update = |cx: &mut Context<Takers>| {
        store.update(cx, |store, cx| {
            store.0[2] += 1;
            cx.notify();
        })
    };
    assert_eq!(change(&|_, cx| update(cx)), start);
    // Also when everything around it is built again.
    assert_eq!(change(&|_, cx| { update(cx); cx.notify() }), start);
    let one = change(&|takers, cx| App::notify(cx, takers.0[1].entity_id()));
    assert_eq!(one, [start[0], start[1] + 1, start[2]]);
    assert_eq!(change(&|_, cx| cx.notify()), one);
}

/// Says how deep something is to everything inside it.
struct Deep(usize, AnyElement);

impl Element for Deep {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.with_surroundings(self.0, |window| self.1.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_surroundings(self.0, |window| self.1.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_surroundings(self.0, |window| self.1.paint(window, cx));
    }
}

/// Notes how deep it is while it is built, prepainted and painted.
struct Diver(Rc<RefCell<Vec<Option<usize>>>>);

impl Render for Diver {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let note = |seen: &Rc<RefCell<Vec<Option<usize>>>>, window: &Window| {
            seen.borrow_mut().push(window.surroundings::<usize>().copied());
        };
        note(&self.0, window);
        let (prepaints, paints) = (self.0.clone(), self.0.clone());
        crate::canvas(
            move |_, window, _| note(&prepaints, window),
            move |_, (), window, _| note(&paints, window),
        )
        .size(px(10.))
    }
}

struct Sea {
    depth: usize,
    diver: Entity<Diver>,
}

impl Render for Sea {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let diver = self.diver.clone();
        div().child(Deep(self.depth, Deep(self.depth, diver.into_any_element()).into_any_element()))
    }
}

#[test]
fn a_view_that_is_built_on_its_own_knows_what_is_around_it() {
    let mut cx = TestAppContext::single();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let window = cx.add_window({
        let seen = seen.clone();
        move |_, cx| Sea { depth: 3, diver: cx.new(|_| Diver(seen)) }
    });
    let mut change = |change: &dyn Fn(&mut Sea, &mut Context<Sea>)| {
        window.update(&mut cx, |sea, _, cx| change(sea, cx)).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
            assert!(window.surroundings::<usize>().is_none());
        })
        .unwrap();
        seen.take()
    };
    change(&|_, _| {});
    assert_eq!(change(&|sea, cx| App::notify(cx, sea.diver.entity_id())), [Some(3); 3]);
    // Nothing is said that is new.
    assert_eq!(change(&|_, cx| cx.notify()), []);
    let deeper = change(&|sea, cx| {
        sea.depth = 4;
        cx.notify();
    });
    assert_eq!(deeper, [Some(4); 3]);
}
