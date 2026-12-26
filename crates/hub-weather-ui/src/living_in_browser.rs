//! In a browser the sky has its colours, but nothing in it moves yet: the graphics card only answers later there, and what
//! draws the clouds waits for it.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Window};

use crate::look::Look;

pub struct LivingSky(Look);

impl LivingSky {
    pub fn new(look: Look, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self(look)
    }

    /// Shows something else from now on.
    pub fn look(&mut self, look: Look, cx: &mut Context<Self>) {
        if self.0 != look {
            self.0 = look;
            cx.notify();
        }
    }
}

impl Render for LivingSky {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.drawn().relative().size_full()
    }
}
