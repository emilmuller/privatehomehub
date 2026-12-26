//! Several things in one place that is too small for more than one of them, such as a widget. Turning the mouse wheel over
//! it goes on to the next one, and dots at the edge say how many there are.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ScrollEvent, SharedString, div, px};
use web_time::Instant;

use crate::ActiveStyle;

/// One turn of the wheel says that it turned many times.
const NEXT_TURN: Duration = Duration::from_millis(280);

/// How far somebody has gone through it.
#[derive(Default)]
pub struct Leaf {
    at: usize,
    turned: Option<Instant>,
}

impl Leaf {
    /// Which one is to be seen, of so many.
    pub fn at(&self, count: usize) -> usize {
        self.at.min(count.saturating_sub(1))
    }

    /// Back to the first.
    pub fn begin(&mut self) {
        self.at = 0;
    }

    /// To the next one, or the one before. After the last comes the first. Says whether there is another one.
    pub fn turn(&mut self, forward: bool, count: usize) -> bool {
        if count < 2 {
            return false;
        }
        self.at = (self.at(count) + if forward { 1 } else { count - 1 }) % count;
        self.turned = Some(Instant::now());
        true
    }

    /// The same when somebody turns the wheel.
    pub fn wheel(&mut self, event: &ScrollEvent, count: usize) -> bool {
        let far = event.delta.pixel_delta(px(20.)).y;
        let is_same_turn = self.turned.is_some_and(|turned| turned.elapsed() < NEXT_TURN);
        far != px(0.) && !is_same_turn && self.turn(far < px(0.), count)
    }

    /// They are to be seen while the pointer is over the `group` that this is in, which has to be `relative`.
    pub fn dots(&self, group: impl Into<SharedString>, count: usize, cx: &App) -> Option<Div> {
        const MOST: usize = 12;
        if count < 2 {
            return None;
        }
        let (at, ink) = (self.at(count), cx.style().colors.text);
        // Of very many, only some have room.
        let first = at.saturating_sub(MOST / 2).min(count.saturating_sub(MOST));
        let dot = |index: usize| {
            let ink = if index == at { ink } else { ink.opacity(0.35) };
            div().size(px(5.)).rounded_full().bg(ink)
        };
        let dots = (first..count.min(first + MOST)).map(dot);
        let column = div().absolute().right(px(6.)).top_0().bottom_0().flex().flex_col().justify_center().gap(px(5.));
        Some(column.invisible().group_hover(group, |this| this.visible()).children(dots))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_the_last_comes_the_first() {
        let mut leaf = Leaf::default();
        assert!(!leaf.turn(true, 1), "there is nothing else");
        assert!(leaf.turn(true, 3) && leaf.at(3) == 1);
        assert!(leaf.turn(true, 3) && leaf.at(3) == 2);
        assert_eq!(leaf.at(2), 1, "one of them is gone");
        assert!(leaf.turn(true, 3) && leaf.at(3) == 0);
        assert!(leaf.turn(false, 3) && leaf.at(3) == 2);
    }
}
