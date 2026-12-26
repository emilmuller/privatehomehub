// Modified by Longbridge for gpui-fast.
//! Tests of how retained subtrees record what they read. See
//! [`crate::fast::dependencies`].

use crate::fast::dependencies::merge_sorted;
use crate::{AppContext, TestAppContext};
use std::rc::Rc;

#[test]
fn merging_sorted_lists_shares_one_that_holds_the_other() {
    let all: Rc<[u32]> = Rc::from([1, 3, 5, 7]);
    let some: Rc<[u32]> = Rc::from([3, 7]);
    let empty: Rc<[u32]> = Rc::from([]);

    assert!(Rc::ptr_eq(&merge_sorted(&all, &some), &all));
    assert!(Rc::ptr_eq(&merge_sorted(&some, &all), &all));
    assert!(Rc::ptr_eq(&merge_sorted(&all, &empty), &all));
    assert!(Rc::ptr_eq(&merge_sorted(&empty, &some), &some));

    let other: Rc<[u32]> = Rc::from([2, 3, 8]);
    assert_eq!(&*merge_sorted(&all, &other), &[1, 2, 3, 5, 7, 8]);
    assert_eq!(&*merge_sorted(&other, &all), &[1, 2, 3, 5, 7, 8]);
}

/// A subtree built again, frame after frame, reading what it read before,
/// takes the list of what it read that it had, rather than a new one.
#[test]
fn a_subtree_built_again_reading_the_same_takes_the_list_it_had() {
    use crate::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, TestAppContext,
        Window, div,
    };

    struct Shared(u32);
    struct Reader(Entity<Shared>);
    impl Render for Reader {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().child(format!("{}", self.0.read(cx).0))
        }
    }
    struct Readers(Vec<Entity<Reader>>);
    impl Render for Readers {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().children(self.0.iter().cloned())
        }
    }

    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, cx| {
        let shared = cx.new(|_| Shared(0));
        Readers((0..3).map(|_| cx.new(|_| Reader(shared.clone()))).collect())
    });
    let lists = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            // Every reader built again, reading what it read before.
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .rendered_frame
                .retained
                .records
                .iter()
                .filter(|record| record.own_dependencies.entities.len() == 2)
                .map(|record| record.own_dependencies.entities.clone())
                .collect::<Vec<_>>()
        })
        .unwrap()
    };
    let first = lists(&mut cx);
    assert_eq!(first.len(), 3, "each reader reads itself and the model");
    let second = lists(&mut cx);
    assert_eq!(second.len(), 3);
    for (first, second) in first.iter().zip(&second) {
        assert!(
            Rc::ptr_eq(first, second),
            "a subtree built again reading the same should take the list it had"
        );
    }
}

/// After [`crate::App::draw_changed`] only what read a global that changed is built again, also deep inside others.
#[crate::test]
fn drawing_what_changed_builds_what_read_a_global(cx: &mut TestAppContext) {
    use crate::{Entity, IntoElement, ParentElement, Render, Styled, div, px};
    use std::{cell::Cell, rc::Rc};

    struct Said(u32);
    impl crate::Global for Said {}

    struct Counts {
        reads: bool,
        built: Rc<Cell<usize>>,
    }

    impl Render for Counts {
        fn render(
            &mut self,
            _: &mut crate::Window,
            cx: &mut crate::Context<Self>,
        ) -> impl IntoElement {
            self.built.set(self.built.get() + 1);
            let color = if self.reads { cx.global::<Said>().0 } else { 1 };
            div().size(px(10.)).bg(crate::rgb(color))
        }
    }

    struct Both(Entity<Counts>, Entity<Counts>, Rc<Cell<usize>>);

    impl Render for Both {
        fn render(
            &mut self,
            _: &mut crate::Window,
            _: &mut crate::Context<Self>,
        ) -> impl IntoElement {
            self.2.set(self.2.get() + 1);
            div()
                .child(div().child(self.0.clone()))
                .child(self.1.clone())
        }
    }

    struct Page(Entity<Both>);

    impl Render for Page {
        fn render(
            &mut self,
            _: &mut crate::Window,
            _: &mut crate::Context<Self>,
        ) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    let [reads, others, around] = [(); 3].map(|()| Rc::<Cell<usize>>::default());
    cx.update(|cx| cx.set_global(Said(20)));
    let window = cx.add_window(|_, cx| {
        let of = |reads, built: &Rc<Cell<usize>>| Counts {
            reads,
            built: built.clone(),
        };
        let both = Both(
            cx.new(|_| of(true, &reads)),
            cx.new(|_| of(false, &others)),
            around.clone(),
        );
        Page(cx.new(|_| both))
    });
    let counts = || [reads.get(), others.get(), around.get()];
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let before = counts();
    cx.update(|cx| {
        cx.set_global(Said(30));
        cx.draw_changed();
    });
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert_eq!(counts(), [before[0] + 1, before[1], before[2]]);
}
