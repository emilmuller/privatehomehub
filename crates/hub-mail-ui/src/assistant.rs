//! What the assistant does with the mail: what it found in it, tasks in the person's own words, and what it may do in each mailbox.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::HomeAssistant;
use hub_chat_ui::tasks::{ShowChat, Tasks};
use hub_client::protocol::mail::MAIL;
use hub_ui::{ActiveStyle, PAGE_WIDTH, Segmented, StyledText, Toolbar, motion::Rise, screen};

use crate::{access::AllAccess, overview::Overview};

const EXAMPLES: [&str; 4] = [
    "Sort all my mail",
    "Unsubscribe me from newsletters I never read",
    "Reply to my mail, but ask me before you send anything",
    "Every morning, tell me what I need to know from my mail",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Overview,
    Tasks,
    Access,
}

const PARTS: [Part; 3] = [Part::Overview, Part::Tasks, Part::Access];

pub struct Assistant {
    part: Part,
    overview: Entity<Overview>,
    tasks: Entity<Tasks>,
    access: Entity<AllAccess>,
}

impl Assistant {
    pub fn new(overview: Entity<Overview>, cx: &mut Context<Self>) -> Self {
        let tasks = cx.new(|cx| Tasks::new(Some(MAIL), &EXAMPLES, cx));
        cx.subscribe(&tasks, |_, _, ShowChat(chat), cx| hub_chat_ui::show(*chat, cx)).detach();
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        Self { part: Part::Overview, overview, tasks, access: cx.new(AllAccess::new) }
    }

    /// How many answers it waits for.
    pub fn questions(&self, cx: &Context<impl Sized>) -> usize {
        self.tasks.read(cx).questions()
    }

    /// Somebody comes back to the page.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        self.tasks.update(cx, |tasks, cx| tasks.come_back(cx));
        // The number next to its name said that something waits here.
        self.part = if self.questions(cx) > 0 { Part::Tasks } else { Part::Overview };
        cx.notify();
    }
}

impl Render for Assistant {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let about = |words: SharedString, part: AnyElement| {
            let words = div().text_body(&style).text_color(style.colors.text_secondary).child(words);
            div().flex().flex_col().gap(px(16.)).child(words).child(part).into_any_element()
        };
        let tasks = format!(
            "Describe in your own words what {} should do with your mail. Tasks run on your hub, even when your computer \
             is off.",
            HomeAssistant::called(cx)
        );
        let access = "Tasks and chats never do more than you allow here. Nobody else in your home can see your mail, not \
                      even through the assistant.";
        let part = match self.part {
            Part::Overview => self.overview.clone().into_any_element(),
            Part::Tasks => about(tasks.into(), self.tasks.clone().into_any_element()),
            Part::Access => about(access.into(), self.access.clone().into_any_element()),
        };
        let names = PARTS.map(|part| match (part, self.questions(cx)) {
            (Part::Overview, _) => "Overview".into(),
            (Part::Tasks, 0) => "Tasks".into(),
            (Part::Tasks, questions) => format!("Tasks {questions}").into(),
            (Part::Access, _) => "Access".into(),
        });
        let here = PARTS.iter().position(|part| *part == self.part).unwrap_or_default();
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.part = PARTS[index];
                cx.notify();
            });
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .max_w(PAGE_WIDTH)
            .child(div().flex().child(Segmented::of("assistant-parts", names.into(), here, pick)))
            .child(div().child(part).rise(("assistant-part", here), 0))
            .rise("mail-assistant", 0);
        let page = div().id("mail-assistant").size_full().overflow_y_scroll().px(px(28.)).pt(px(6.)).pb(px(36.));
        screen(Toolbar::new(HomeAssistant::name(cx)).inner().bare(), page.child(content), cx)
    }
}
