// Added for Private Home Hub.
//! Tests of which views are built again when the focus moves. See [`crate::fast::focus_reads`].

use crate::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, TestAppContext, Window, WindowHandle, div, px,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq)]
enum Asks {
    Nothing,
    /// Its style does, as that of a button.
    HasIt,
    ContainsIt,
}

struct Part {
    asks: Asks,
    focus: FocusHandle,
    inside: Option<Entity<Part>>,
    built: Rc<Cell<usize>>,
    answer: Rc<Cell<bool>>,
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.built.set(self.built.get() + 1);
        if self.asks == Asks::ContainsIt {
            self.answer.set(self.focus.contains_focused(window, cx));
        }
        let this = div()
            .size(px(20.))
            .track_focus(&self.focus)
            .children(self.inside.clone());
        match self.asks {
            Asks::HasIt => this.focus(|this| this.bg(crate::red())),
            _ => this,
        }
    }
}

struct Page {
    parts: Vec<Entity<Part>>,
    built: Rc<Cell<usize>>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.built.set(self.built.get() + 1);
        div().children(self.parts.iter().cloned())
    }
}

struct Shown {
    window: WindowHandle<Page>,
    parts: Vec<Entity<Part>>,
}

impl Shown {
    fn new(cx: &mut TestAppContext, asks: &[Asks]) -> Self {
        let mut parts = Vec::new();
        let window = cx.add_window(|_, cx| {
            parts.extend(asks.iter().map(|asks| part(*asks, cx)));
            Page {
                parts: parts.clone(),
                built: Rc::default(),
            }
        });
        let this = Self { window, parts };
        this.frame(cx);
        this
    }

    /// Draws if something has to be drawn, and says how often each part and the page were built for that.
    fn frame(&self, cx: &mut TestAppContext) -> (Vec<usize>, usize) {
        self.window
            .update(cx, |_, window, cx| {
                if window.invalidator.is_dirty() {
                    window.draw(cx).clear(cx);
                }
            })
            .unwrap();
        let parts = self.parts.iter();
        let parts = parts.map(|part| cx.read(|cx| part.read(cx).built.take()));
        (
            parts.collect(),
            self.window
                .read_with(cx, |page, _| page.built.take())
                .unwrap(),
        )
    }

    fn focus(&self, part: usize, cx: &mut TestAppContext) {
        let handle = cx.read(|cx| self.parts[part].read(cx).focus.clone());
        self.window
            .update(cx, |_, window, cx| window.focus(&handle, cx))
            .unwrap();
    }

    fn reds(&self, cx: &mut TestAppContext) -> usize {
        self.window
            .update(cx, |_, window, _| {
                let quads = window.rendered_frame.scene.quads.iter();
                quads
                    .filter(|quad| quad.background == crate::red().into())
                    .count()
            })
            .unwrap()
    }
}

fn part(asks: Asks, cx: &mut crate::App) -> Entity<Part> {
    cx.new(|cx| Part {
        asks,
        focus: cx.focus_handle(),
        inside: None,
        built: Rc::default(),
        answer: Rc::default(),
    })
}

#[crate::test]
fn only_what_had_it_and_what_gets_it_is_built(cx: &mut TestAppContext) {
    let shown = Shown::new(cx, &[Asks::HasIt, Asks::HasIt, Asks::HasIt, Asks::Nothing]);
    assert_eq!(shown.frame(cx), (vec![0; 4], 0));
    shown.focus(0, cx);
    assert_eq!(shown.frame(cx), (vec![1, 0, 0, 0], 0));
    assert_eq!(shown.reds(cx), 1);
    shown.focus(1, cx);
    assert_eq!(shown.frame(cx), (vec![1, 1, 0, 0], 0));
    assert_eq!(shown.reds(cx), 1);
    // It doesn't show the focus, but takes the keys.
    shown.focus(3, cx);
    assert_eq!(shown.frame(cx), (vec![0, 1, 0, 1], 0));
    assert_eq!(shown.reds(cx), 0);
    let _ = shown.window.update(cx, |_, window, cx| window.blur(cx));
    assert_eq!(shown.frame(cx), (vec![0, 0, 0, 1], 0));
}

#[crate::test]
fn what_is_around_it_hears_of_something_new_that_has_it(cx: &mut TestAppContext) {
    let shown = Shown::new(cx, &[Asks::ContainsIt, Asks::ContainsIt]);
    let answers = |cx: &mut TestAppContext| {
        let parts = shown.parts.iter();
        let parts = parts.map(|part| cx.read(|cx| part.read(cx).answer.get()));
        parts.collect::<Vec<_>>()
    };
    // Something opens in the first part, and has the focus from the beginning.
    let field = cx.update(|cx| part(Asks::HasIt, cx));
    shown.parts[0].update(cx, |part, cx| {
        part.inside = Some(field.clone());
        cx.notify();
    });
    let handle = cx.read(|cx| field.read(cx).focus.clone());
    let _ = shown
        .window
        .update(cx, |_, window, cx| window.focus(&handle, cx));
    // It is built because it holds something new, and once more because nobody knew where that was until it was drawn.
    let (first, second) = (shown.frame(cx), shown.frame(cx));
    assert_eq!(first.0[0] + second.0[0], 2);
    assert_eq!((first.0[1] + second.0[1], first.1 + second.1), (0, 0));
    assert_eq!(answers(cx), [true, false]);
    assert_eq!(shown.reds(cx), 1);
    assert_eq!(shown.frame(cx), (vec![0; 2], 0), "that was all");
    shown.focus(1, cx);
    assert_eq!(shown.frame(cx), (vec![1, 1], 0));
    assert_eq!(answers(cx), [false, true]);
}
