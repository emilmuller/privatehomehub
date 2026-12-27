// Added for Private Home Hub.
//! What an element tells everything that is drawn inside it, such as that it is behind the toolbar of its page.
//!
//! An element could put that into a global while it draws what is in it. But a view inside it can also be built on its own,
//! while the element is drawn from the last frame and doesn't say anything. So the window keeps it like the text style, and a
//! view that is built on its own finds what was around it when it was built the last time.
//!
//! Nothing gets through to what is [`deferred`](crate::deferred), because that is drawn elsewhere, on top of everything.

use crate::Window;
use std::{any::Any, mem, rc::Rc};

/// All that was said around a place, from the inside to the outside.
#[derive(Clone, Default)]
pub(crate) struct Surroundings(Option<Rc<Said>>);

struct Said {
    value: Box<dyn Any>,
    is_same: fn(&dyn Any, &dyn Any) -> bool,
    around: Surroundings,
}

impl PartialEq for Surroundings {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                Rc::ptr_eq(a, b)
                    || (a.is_same)(a.value.as_ref(), b.value.as_ref()) && a.around == b.around
            }
            _ => false,
        }
    }
}

fn is_same<T: PartialEq + 'static>(a: &dyn Any, b: &dyn Any) -> bool {
    matches!((a.downcast_ref::<T>(), b.downcast_ref::<T>()), (Some(a), Some(b)) if a == b)
}

impl Window {
    /// Tells `value` to everything that `draw` lays out, prepaints or paints. An element does this in each of the three.
    pub fn with_surroundings<T: PartialEq + 'static, R>(
        &mut self,
        value: T,
        draw: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let around = self.surroundings.clone();
        let said = Said { value: Box::new(value), is_same: is_same::<T>, around };
        let before = mem::replace(&mut self.surroundings, Surroundings(Some(Rc::new(said))));
        let drawn = draw(self);
        self.surroundings = before;
        drawn
    }

    /// The value of this type that the closest element around said.
    pub fn surroundings<T: 'static>(&self) -> Option<&T> {
        let mut around = &self.surroundings;
        while let Some(said) = &around.0 {
            if let Some(value) = said.value.downcast_ref() {
                return Some(value);
            }
            around = &said.around;
        }
        None
    }
}
