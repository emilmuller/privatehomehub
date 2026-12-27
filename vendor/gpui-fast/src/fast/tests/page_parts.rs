//! Tests of [`Entity::draw`], [`Entity::aside`] and [`Window::with_surroundings`]: views that show a part of what another
//! entity holds, inside of something else. Also of views in something that is laid out apart from the page.

use crate::{
    AnyElement, App, AppContext as _, Bounds, Context, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels, Render,
    StyleRefinement, Styled as _, TestAppContext, WeakEntity, Window, div, px, uniform_list,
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

/// Something as high as it says, that notes where it was drawn each time it is built.
struct Block {
    height: f32,
    seen: Rc<RefCell<Vec<Bounds<Pixels>>>>,
}

impl Render for Block {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = self.seen.clone();
        let note = crate::canvas(move |bounds, _, _| seen.borrow_mut().push(bounds), |_, _, _, _| {});
        div().w_full().h(px(self.height)).child(note.size_full())
    }
}

/// A block above, and under it two that are only laid out once it is known how much room there is: one takes what it
/// gets, and one is as high as it likes.
struct Stage {
    above: Entity<Block>,
    fixed: Entity<Block>,
    free: Entity<Block>,
    builds: Rc<Cell<usize>>,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        let fixed = self.fixed.clone().cached(StyleRefinement::default().size_full());
        let free = self.free.clone();
        let apart = crate::canvas(
            move |bounds, window, cx| {
                let inside = div().size_full().flex().flex_col().child(div().h(px(50.)).child(fixed)).child(free);
                let mut inside = inside.into_any_element();
                inside.layout_as_root(bounds.size.into(), window, cx);
                inside.prepaint_at(bounds.origin, window, cx);
                inside
            },
            |_, mut inside, window, cx| inside.paint(window, cx),
        );
        div().size(px(300.)).flex().flex_col().child(self.above.clone()).child(apart.w_full().h(px(200.)))
    }
}

#[test]
fn a_view_with_a_fixed_place_is_built_on_its_own_also_where_it_is_laid_out_apart() {
    let mut cx = TestAppContext::single();
    let [above, fixed, free] = [(); 3].map(|()| Rc::new(RefCell::new(Vec::new())));
    let builds = Rc::new(Cell::new(0));
    let window = cx.add_window({
        let (seen, builds) = ([above.clone(), fixed.clone(), free.clone()], builds.clone());
        move |_, cx| {
            let [above, fixed, free] = seen.map(|seen| cx.new(|_| Block { height: 20., seen }));
            Stage { above, fixed, free, builds }
        }
    });
    // How often the whole was built, and where the three were drawn that were built.
    let mut change = |change: &dyn Fn(&mut Stage, &mut Context<Stage>)| {
        window.update(&mut cx, |stage, _, cx| change(stage, cx)).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            if window.invalidator.is_dirty() {
                window.draw(cx).clear(cx);
            }
        })
        .unwrap();
        let tops = [&above, &fixed, &free].map(|seen| {
            let tops = seen.take().into_iter().map(|at| at.top().as_f32());
            tops.collect::<Vec<_>>()
        });
        (builds.replace(0), tops)
    };
    let set = |block: &Entity<Block>, height: f32, cx: &mut Context<Stage>| {
        block.update(cx, |block, cx| {
            block.height = height;
            cx.notify();
        })
    };
    change(&|_, _| {});
    for _ in 0..3 {
        let built = change(&|stage, cx| set(&stage.fixed, 20., cx));
        assert_eq!(built, (0, [vec![], vec![20.], vec![]]), "only itself");
    }
    // Together with one that is built again as well, and stays as it was.
    let built = change(&|stage, cx| {
        set(&stage.above, 20., cx);
        set(&stage.fixed, 20., cx);
    });
    assert_eq!(built, (0, [vec![0.], vec![20.], vec![]]));
    // With one that is higher now, everything under it moves.
    let built = change(&|stage, cx| {
        set(&stage.above, 40., cx);
        set(&stage.fixed, 20., cx);
    });
    assert_eq!(built, (1, [vec![0.], vec![40.], vec![90.]]));
    // How high this one is can change what is around it, which nobody would find out.
    let (built, _) = change(&|stage, cx| set(&stage.free, 30., cx));
    assert_eq!(built, 1);
    let built = change(&|stage, cx| set(&stage.fixed, 20., cx));
    assert_eq!(built, (0, [vec![], vec![40.], vec![]]));
}

/// What a field does with a move of the pointer.
#[derive(Clone, Copy, PartialEq)]
enum Heard {
    /// It notes the move in its state, and tells nobody.
    KeepsIt,
    /// It has the page around it shown again.
    TellsThePage,
    /// It sends an event, upon which the page is shown again.
    SendsIt,
    /// It also writes it into something that others can read, and nobody does.
    WritesItDown,
}

struct Form {
    field: Entity<Field>,
}

struct Field {
    heard: Heard,
    page: WeakEntity<Form>,
    moves: usize,
    shown: Rc<Cell<usize>>,
    builds: Rc<Cell<usize>>,
}

struct Moved;

impl crate::EventEmitter<Moved> for Field {}

#[derive(Default)]
struct Moves(usize);

impl crate::Global for Moves {}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        self.shown.set(self.moves);
        let (this, page, heard) = (cx.entity(), self.page.clone(), self.heard);
        crate::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |_: &crate::MouseMoveEvent, phase, _, cx| {
                    if !phase.capture() {
                        return;
                    }
                    this.update(cx, |this, cx| {
                        this.moves += 1;
                        match heard {
                            Heard::SendsIt => cx.emit(Moved),
                            Heard::WritesItDown => cx.default_global::<Moves>().0 += 1,
                            Heard::KeepsIt | Heard::TellsThePage => {}
                        }
                    });
                    if heard == Heard::TellsThePage {
                        cx.notify(page.entity_id());
                    }
                });
            },
        )
        .size_full()
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity_id();
        div().size_full().child(div().size(px(50.)).child(self.field.clone())).child(crate::canvas(
            |_, _, _| {},
            // Something else in the page, such as a list that scrolls.
            move |_, _, window, _| {
                window.on_mouse_event(move |_: &crate::MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() {
                        cx.notify(page);
                    }
                });
            },
        ))
    }
}

/// How often the field is built for three moves of the pointer, and how many of them it shows at the end.
fn build_field(heard: Heard) -> (usize, usize) {
    let mut cx = TestAppContext::single();
    let [shown, builds] = [(); 2].map(|()| Rc::new(Cell::new(0)));
    let window = cx.add_window({
        let (shown, builds) = (shown.clone(), builds.clone());
        move |_, cx: &mut Context<Form>| {
            let page = cx.weak_entity();
            let field = cx.new(|_| Field { heard, page, moves: 0, shown, builds });
            cx.subscribe(&field, |_, _, _: &Moved, cx| cx.notify()).detach();
            Form { field }
        }
    });
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    builds.set(0);
    for step in 1..=3 {
        cx.update_window(window.into(), |_, window, cx| {
            let event = crate::MouseMoveEvent {
                position: crate::point(px(step as f32 * 10.), px(10.)),
                ..Default::default()
            };
            window.dispatch_event(crate::PlatformInput::MouseMove(event), cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    }
    (builds.get(), shown.get())
}

#[test]
fn a_field_that_only_listens_is_not_built() {
    assert_eq!(build_field(Heard::KeepsIt), (0, 0));
    assert_eq!(build_field(Heard::WritesItDown), (0, 0));
}

#[test]
fn a_listener_that_tells_somebody_has_everything_shown() {
    assert_eq!(build_field(Heard::TellsThePage), (3, 3));
    assert_eq!(build_field(Heard::SendsIt), (3, 3));
}

#[test]
fn what_is_beside_an_element_is_not_inside_it() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| crate::Empty);
    cx.update_window(window.into(), |_, window, _| {
        let id = |window: &mut Window| window.element_id_stack.global_id();
        window.with_id("page", |window| {
            let (within, beside, after) = window.with_id("box", |window| {
                let within = window.with_id("bar", id);
                (within, window.with_id_beside("bar", id), id(window))
            });
            assert!(within.starts_with(&after));
            assert!(!beside.starts_with(&after));
            assert_eq!((beside.len(), beside[0].clone()), (after.len(), after[0].clone()));
        });
    })
    .unwrap();
}

struct Placed {
    asks: bool,
    builds: Rc<Cell<usize>>,
}

impl Render for Placed {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.builds.set(self.builds.get() + 1);
        // What has room below the window, for example.
        let top = if self.asks { window.bounds().top() } else { px(0.) };
        div().size(px(50.)).mt(top)
    }
}

struct Both(Entity<Placed>, Entity<Placed>);

impl Render for Both {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone()).child(self.1.clone())
    }
}

#[test]
fn a_window_that_moves_only_builds_what_asked_where_it_is() {
    let mut cx = TestAppContext::single();
    let [asks, other] = [(); 2].map(|()| Rc::new(Cell::new(0)));
    let window = cx.add_window({
        let (asks, other) = (asks.clone(), other.clone());
        move |_, cx| {
            Both(cx.new(|_| Placed { asks: true, builds: asks }), cx.new(|_| Placed { asks: false, builds: other }))
        }
    });
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    [&asks, &other].map(|builds| builds.set(0));
    cx.update_window(window.into(), |_, window, cx| window.bounds_changed(cx)).unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    assert_eq!((asks.get(), other.get()), (1, 0));
}
