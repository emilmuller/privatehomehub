//! Parts of a page that are drawn on their own.
//!
//! A page is one view, and gpui builds a view as a whole: when a list on it scrolls, or something on it moves, the toolbar,
//! the side list and everything else are built again with it, many times a second. A part that is drawn [`apart`] is a view of
//! its own that shows something of the page. What moves in it only has this part built again, and what changes in the rest of
//! the page leaves it alone. When the page itself changes, all of its parts are built again.
//!
//! [`alone`] is for one of many things on a page that move by themselves, such as a photo that comes closer under the pointer.
//! It knows nothing of the page, so it stays as it is until it is given something else.

use std::{ops::Deref, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, Entity, WeakEntity, Window, div};

/// Draws something on its own. It is a function and no closure, so that everything it depends on is in what it is given.
type Draw<G> = fn(&mut Alone<G>, &mut Window, &mut Context<Alone<G>>) -> AnyElement;

/// Something that is drawn on its own, see [`alone`].
pub struct Alone<G> {
    pub given: G,
    draw: Draw<G>,
}

/// Draws something on its own, and only again when `given` is different or something in it moves. It takes the place of what
/// `draw` gives back, so that can have a size as always.
///
/// What to do on a click can be in `given` as [`Does`]. Take it out of there when somebody clicks and not before, because a
/// new one alone doesn't have anything drawn again.
pub fn alone<G: PartialEq + 'static>(
    id: impl Into<ElementId>,
    given: G,
    window: &mut Window,
    cx: &mut App,
    draw: Draw<G>,
) -> Entity<Alone<G>> {
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(id, |there: Option<Entity<Alone<G>>>, _| {
            let it = match there {
                Some(it) if it.read(cx).given == given => {
                    // What is done on a click may still be different, and nobody sees that.
                    it.draw(cx, |it, _| it.given = given);
                    it
                }
                Some(it) => {
                    // It hasn't been drawn in this frame yet, so it doesn't need another one for this.
                    it.update(cx, |it, _| it.given = given);
                    it
                }
                None => cx.new(|_| Alone { given, draw }),
            };
            (it.clone(), it)
        })
    })
}

impl<G: 'static> Render for Alone<G> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.draw)(self, window, cx)
    }
}

/// What happens when somebody does something. One is as good as another, so a new one alone is no reason to draw anything.
pub struct Does<F: ?Sized>(Rc<F>);

impl<F: ?Sized> From<Rc<F>> for Does<F> {
    fn from(does: Rc<F>) -> Self {
        Self(does)
    }
}

impl<F: ?Sized> Clone for Does<F> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<F: ?Sized> Deref for Does<F> {
    type Target = F;

    fn deref(&self) -> &F {
        &self.0
    }
}

impl<F: ?Sized> PartialEq for Does<F> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A part of a page, see [`apart`].
pub type Apart<T, G> = Alone<Part<T, G>>;

/// Draws a part of a page.
type DrawPart<T, G> = fn(&mut T, &G, &mut Window, &mut Context<T>) -> AnyElement;

pub struct Part<T, G> {
    page: WeakEntity<T>,
    given: G,
    draw: DrawPart<T, G>,
}

/// It is always the same function, because each part of a page has a name of its own.
impl<T, G: PartialEq> PartialEq for Part<T, G> {
    fn eq(&self, other: &Self) -> bool {
        self.page == other.page && self.given == other.given
    }
}

/// Draws a part of a page on its own, see [`alone`]. It is drawn again whenever the page is.
///
/// `given` is what the page works out for it, such as how much room there is. Nothing else of what is around a part gets
/// through to it, so anything that isn't in the page has to be in there.
///
/// ```ignore
/// let side = apart("side", folds, window, cx, |this, folds, window, cx| this.side(*folds, window, cx));
/// div().flex().child(side).child(apart("days", room, window, cx, Self::days))
/// ```
pub fn apart<T: 'static, G: PartialEq + 'static>(
    name: impl Into<ElementId>,
    given: G,
    window: &mut Window,
    cx: &mut Context<T>,
    draw: DrawPart<T, G>,
) -> Entity<Apart<T, G>> {
    let part = Part { page: cx.weak_entity(), given, draw };
    alone(name, part, window, cx, |this, window, cx| {
        let Part { page, given, draw } = &this.given;
        match page.upgrade() {
            Some(page) => page.draw(cx, |page, cx| draw(page, given, window, cx)),
            None => div().into_any_element(),
        }
    })
}
