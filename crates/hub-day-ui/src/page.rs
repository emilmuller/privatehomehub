//! Everybody's day in a window of its own, for a second screen or a tablet on the wall.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::keep_in;
use hub_ui::{Toolbar, page_width, screen};

use crate::{DAY, Whole};

/// Between what is on the page and the edges of the window.
const EDGE: f32 = 28.;

pub struct DayPage {
    whole: Entity<Whole>,
}

impl DayPage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx: &mut Context<Self>| Self { whole: cx.new(|cx| Whole::new(false, cx)) })
    }
}

impl Render for DayPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = page_width(window, cx) - px(2. * EDGE);
        self.whole.update(cx, |whole, _| whole.set_width(width));
        let content = div()
            .id("day")
            .size_full()
            .overflow_y_scroll()
            .px(px(EDGE))
            .pt(px(10.))
            .pb(px(28.))
            .child(self.whole.clone());
        screen(Toolbar::new(DAY.name), content, cx)
    }
}
