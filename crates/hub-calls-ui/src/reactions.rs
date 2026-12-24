//! The emoji that people send during a call. They rise through the window and are gone after a moment.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, App, Div, Pixels, Role, SharedString, Size, div, hsla, px};
use hub_calls::Caller;
use hub_ui::{Icon, Picture, motion::settle};

const EMOJI: [(&str, &str); 8] = [
    ("❤️", "Heart"),
    ("👍", "Thumbs up"),
    ("👏", "Applause"),
    ("🎉", "Celebrate"),
    ("😂", "Laugh"),
    ("😮", "Surprised"),
    ("😢", "Sad"),
    ("🤔", "Thinking"),
];
pub const HAND: &str = "✋";
/// How long one is there.
const FLIGHT: Duration = Duration::from_millis(3600);
/// Whoever presses very often does not cover everybody.
const MOST: usize = 24;

struct Flying {
    turn: usize,
    emoji: String,
    name: SharedString,
    since: Instant,
}

/// Those that can be seen at the moment.
#[derive(Default)]
pub struct Flight {
    all: Vec<Flying>,
    count: usize,
}

impl Flight {
    pub fn add(&mut self, emoji: String, name: SharedString) {
        self.all.retain(|flying| flying.since.elapsed() < FLIGHT);
        if self.all.len() >= MOST {
            self.all.remove(0);
        }
        self.count += 1;
        self.all.push(Flying { turn: self.count, emoji, name, since: Instant::now() });
    }

    /// Fills its parent, and lets every click through.
    pub fn view(&self, view: Size<Pixels>, is_small: bool) -> Div {
        let size = px(if is_small { 26. } else { 46. });
        let flying = self.all.iter().filter(|flying| flying.since.elapsed() < FLIGHT).map(|flying| {
            // Spread over the left part of the window, with none twice in a row at the same place.
            let share = (flying.turn as f32 * 0.618_034).fract();
            let left = view.width * if is_small { 0.06 + 0.6 * share } else { 0.03 + 0.24 * share };
            let (from, rises) = (view.height * 0.1, view.height * 0.62);
            let sway = px(7. + 7. * share);
            let name = div()
                .px(px(8.))
                .rounded_full()
                .bg(hsla(0., 0., 0., 0.55))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(gpui_kit::white())
                .child(flying.name.clone());
            div()
                .absolute()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.))
                .child(Picture::as_sent(&flying.emoji).size(size))
                .when(!is_small, |this| this.child(name))
                .with_animation(("flying", flying.turn), Animation::new(FLIGHT), move |this, t| {
                    let up = 0.35 * settle((t * 2.4).min(1.)) + 0.65 * t;
                    let shown = (t / 0.05).min((1. - t) / 0.3).clamp(0., 1.);
                    this.left(left + sway * (t * 9. + share * 6.).sin()).bottom(from + rises * up).opacity(shown)
                })
        });
        div().absolute().inset_0().overflow_hidden().children(flying)
    }
}

/// What there is to send. In a group, people can also raise their hand.
pub fn choice(caller: &Caller, hand: Option<bool>, _: &App) -> Div {
    let emoji = EMOJI.map(|(emoji, name)| {
        let caller = caller.clone();
        div()
            .id(name)
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .items_center()
            .justify_center()
            .size(px(38.))
            .rounded_full()
            .cursor_pointer()
            .hover(|this| this.bg(hsla(0., 0., 1., 0.16)))
            .active(|this| this.bg(hsla(0., 0., 1., 0.28)))
            .on_click(move |_, _, _| caller.react(emoji))
            .child(Picture::as_sent(emoji).size(px(25.)))
    });
    let hand = hand.map(|is_up| {
        let caller = caller.clone();
        let words = if is_up { "Lower hand" } else { "Raise hand" };
        div()
            .id("hand")
            .role(Role::Button)
            .aria_label(words)
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(38.))
            .ml(px(4.))
            .pl(px(12.))
            .pr(px(15.))
            .rounded_full()
            .cursor_pointer()
            .bg(hsla(0., 0., 1., if is_up { 0.92 } else { 0.12 }))
            .hover(move |this| this.bg(hsla(0., 0., 1., if is_up { 1. } else { 0.2 })))
            .text_size(px(13.))
            .text_color(if is_up { hsla(0.62, 0.3, 0.16, 1.) } else { gpui_kit::white() })
            .on_click(move |_, _, _| caller.raise_hand(!is_up))
            .child(Picture::as_sent(HAND).size(px(19.)))
            .child(words)
    });
    div().flex().items_center().gap(px(2.)).children(emoji).children(hand)
}

/// Beside the name of somebody who has raised their hand.
pub fn hand_sign(is_tiny: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(if is_tiny { 20. } else { 30. }))
        .rounded_full()
        .bg(hsla(0.12, 0.95, 0.6, 1.))
        .child(
            Icon::Named("raise-hand")
                .size(px(if is_tiny { 12. } else { 18. }))
                .plain()
                .text_color(hsla(0.62, 0.3, 0.12, 1.)),
        )
}
