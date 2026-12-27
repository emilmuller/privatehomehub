//! Shows the icon of the assistant in every size and whatever it does, and counts how often the page is drawn for it:
//! `cargo run -p hub-ui --example assistant_icon`.
//!
//! The row at the bottom goes through a whole conversation again and again. Its words draw the page, as they do in the app.
//! `STILL` in the environment leaves that out, so that only the icons themselves cost something.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};
use hub_ui::{ActiveStyle, AssistantIcon, Mood, Scrolls, StyledText};

struct Page {
    drawn: usize,
    mood: Mood,
    letters: usize,
}

const SIZES: [f32; 8] = [12., 14., 16., 22., 26., 46., 60., 120.];

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn += 1;
        let style = cx.style();
        let row = |name: &'static str, mood: Mood, letters: usize| {
            let icons =
                SIZES.map(|size| AssistantIcon::new((name, size as usize), px(size)).mood(mood).letters(letters));
            let label = div().w(px(90.)).child(name);
            div().flex().items_center().gap(px(20.)).text_body(&style).child(label).children(icons)
        };
        let list = (0..40_usize).map(|number| {
            let mood = if number % 4 == 1 { Mood::Thinking } else { Mood::Resting };
            let icon = AssistantIcon::new(("row", number), px(14.)).mood(mood);
            let words = SharedString::from(format!("Chat {number}"));
            div().flex().items_center().gap(px(8.)).h(px(28.)).text_body(&style).child(icon).child(words)
        });
        let rows = [
            row("Resting", Mood::Resting, 0),
            row("Listening", Mood::Listening, 0),
            row("Thinking", Mood::Thinking, 0),
            row("Speaking", Mood::Speaking, 0),
            row("All of it", self.mood, self.letters),
        ];
        let page = div().flex().flex_col().gap(px(28.));
        let page = page.child(div().text_body(&style).child(format!("Drawn {} times", self.drawn))).children(rows);
        let list = div().id("list").w(px(120.)).h_full().scrolls().children(list);
        div().size_full().flex().gap(px(24.)).p(px(24.)).bg(style.colors.window).child(page).child(list)
    }
}

/// What it does, how many words there are to it, and how long each takes.
const CONVERSATION: [(Mood, u32, u64); 4] =
    [(Mood::Listening, 18, 110), (Mood::Thinking, 1, 3200), (Mood::Speaking, 60, 60), (Mood::Resting, 1, 2200)];

fn main() {
    gpui_kit::application().with_assets(hub_ui::Assets).run(|cx| {
        hub_ui::init(cx);
        cx.open_window(Default::default(), |window, cx| {
            let page = cx.new(|_| Page { drawn: 0, mood: Mood::Resting, letters: 0 });
            let changing = page.downgrade();
            let talks = window.spawn(cx, async move |cx| {
                for (mood, words, pause) in CONVERSATION.into_iter().cycle() {
                    for word in 0..words {
                        let change = |page: &mut Page, cx: &mut Context<Page>| {
                            page.mood = mood;
                            page.letters = if word == 0 { 1 } else { page.letters + if words > 20 { 6 } else { 1 } };
                            cx.notify();
                        };
                        if changing.update(cx, change).is_err() {
                            return;
                        }
                        cx.background_executor().timer(Duration::from_millis(pause)).await;
                    }
                }
            });
            if std::env::var_os("STILL").is_none() {
                talks.detach();
            }
            page
        })
        .detach();
    });
}
