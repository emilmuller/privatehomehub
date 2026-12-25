//! The page of what the AI does without being told each time: the scheduled tasks of whoever is signed in, how much it does without
//! being asked, and what came of that.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Pixels, Window, div, px};
use hub_ui::{ActiveStyle, Card, Icon, Style, StyledText};

use crate::{
    bubble::WIDTH,
    ideas::Noticed,
    tasks::{ShowChat, Tasks},
};

pub const NAME: &str = "Scheduled";

const EXAMPLES: [&str; 3] =
    ["Sort all my mail", "Tell me every morning what's on today", "Add new photos to the right albums"];

pub struct Jobs {
    tasks: Entity<Tasks>,
    noticed: Entity<Noticed>,
}

impl EventEmitter<ShowChat> for Jobs {}

impl Jobs {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let tasks = cx.new(|cx| Tasks::new(None, &EXAMPLES, cx));
        cx.subscribe(&tasks, |_, _, ShowChat(chat), cx| cx.emit(ShowChat(*chat))).detach();
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        let noticed = cx.new(Noticed::new);
        cx.subscribe(&noticed, |_, _, ShowChat(chat), cx| cx.emit(ShowChat(*chat))).detach();
        Self { tasks, noticed }
    }

    /// Somebody comes back to the page.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        self.tasks.update(cx, |tasks, cx| tasks.come_back(cx));
    }

    /// How many tasks are not paused.
    pub fn running(&self, cx: &App) -> usize {
        self.tasks.read(cx).running()
    }
}

impl Render for Jobs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = "How much your assistant does without being asked. Even at the highest level, it asks before writing \
                     to people outside your home, paying for something, unlocking a door or deleting something \
                     permanently.";
        let asked = "They run on your hub, even when your computer is off. You can also ask for one in a chat.";
        let section = |title: &'static str, words: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_subtitle(&style).child(title))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
        };
        div().id("jobs").size_full().overflow_y_scroll().child(
            div().flex().justify_center().px(px(24.)).pt(px(16.)).pb(px(48.)).child(
                div()
                    .w_full()
                    .max_w(px(WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(section("Scheduled tasks", asked))
                    .child(self.tasks.clone())
                    .child(section("Autonomy", words).pt(px(16.)))
                    .child(self.noticed.clone()),
            ),
        )
    }
}

/// The light under the pointer has the corners of the card, where the row touches them.
pub fn edges<E: Styled>(row: E, is_first: bool, is_last: bool, style: &Style) -> E {
    let round = |row: E, is_there: bool, with: fn(E, Pixels) -> E| {
        if is_there { with(row, style.metrics.card_radius) } else { row }
    };
    round(round(row, is_first, |row, radius| row.rounded_t(radius)), is_last, |row, radius| row.rounded_b(radius))
}

pub fn nothing(icon: Icon, title: &'static str, text: &'static str, cx: &App) -> AnyElement {
    let style = cx.style();
    let words = div().flex().flex_col().items_center().gap(px(6.)).py(px(28.)).px(px(24.)).text_center();
    let words = words
        .child(icon.size(px(24.)).text_color(style.colors.accent_text).mb(px(6.)))
        .child(div().text_strong(&style).child(title))
        .child(div().max_w(px(460.)).text_body(&style).text_color(style.colors.text_secondary).child(text));
    Card::new().child(words).into_any_element()
}
