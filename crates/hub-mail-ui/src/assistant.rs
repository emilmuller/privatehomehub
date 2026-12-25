//! What the assistant does with the mail: tasks in the person's own words, and what it may do in each mailbox.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_app::HomeAssistant;
use hub_chat_ui::tasks::{ShowChat, Tasks};
use hub_client::protocol::mail::MAIL;
use hub_ui::{ActiveStyle, PAGE_WIDTH, StyledText, Toolbar, motion::Rise, screen};

use crate::access::AllAccess;

const EXAMPLES: [&str; 4] = [
    "Sort all my mail",
    "Unsubscribe me from newsletters I never read",
    "Reply to my mail, but ask me before you send anything",
    "Every morning, tell me what I need to know from my mail",
];

pub struct Assistant {
    tasks: Entity<Tasks>,
    access: Entity<AllAccess>,
}

impl Assistant {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let tasks = cx.new(|cx| Tasks::new(Some(MAIL.id), &EXAMPLES, cx));
        cx.subscribe(&tasks, |_, _, ShowChat(chat), cx| hub_chat_ui::show(*chat, cx)).detach();
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        Self { tasks, access: cx.new(AllAccess::new) }
    }

    /// How many answers it waits for.
    pub fn questions(&self, cx: &Context<impl Sized>) -> usize {
        self.tasks.read(cx).questions()
    }

    /// Somebody comes back to the page.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        self.tasks.update(cx, |tasks, cx| tasks.come_back(cx));
    }
}

impl Render for Assistant {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let section = |title: &'static str, words: SharedString| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_subtitle(&style).child(title))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
        };
        let tasks = format!(
            "Describe in your own words what {} should do with your mail. Tasks run on your hub, even when your computer \
             is off.",
            HomeAssistant::called(cx)
        );
        let access = "Tasks and chats never do more than you allow here. Nobody else in your home can see your mail, not \
                      even through the assistant.";
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .max_w(PAGE_WIDTH)
            .child(section("Tasks", tasks.into()))
            .child(self.tasks.clone())
            .child(section("Access", access.into()).pt(px(16.)))
            .child(self.access.clone())
            .rise("mail-assistant", 0);
        let page = div().id("mail-assistant").size_full().overflow_y_scroll().px(px(28.)).pt(px(6.)).pb(px(36.));
        screen(Toolbar::new(HomeAssistant::name(cx)).inner().bare(), page.child(content), cx)
    }
}
