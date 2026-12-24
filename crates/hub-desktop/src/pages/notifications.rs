use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_app::{About, Section, tell_about, tells_about};
use hub_ui::{ActiveStyle, Card, Icon, StyledText, page, row, switch};

pub const NOTIFICATIONS: Section =
    Section::new("notifications", "Notifications", Icon::Bell, |_, cx| cx.new(|_| Notifications).into()).setting();

/// What this computer tells about. How that looks and sounds, and quiet hours, are up to the system.
struct Notifications;

const KINDS: [(About, Icon, &str, &str); 6] = [
    (About::Messages, Icon::Named("messages"), "Messages", "New messages in chats that aren't open."),
    (About::Mail, Icon::Named("mail"), "Mail", "Mail from people. Newsletters and receipts don't notify you."),
    (About::Reminders, Icon::Calendar, "Reminders", "Reminders for calendar events."),
    (About::Assistant, Icon::Sparkle, "Your assistant", "When it has something to tell you or needs an answer."),
    (About::Posts, Icon::Named("posts"), "Posts and comments", "New posts, and comments on yours."),
    (About::Homes, Icon::Named("homes"), "Other homes", "When a home connects or disconnects."),
];

impl Render for Notifications {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = KINDS.into_iter().enumerate().map(|(index, (about, icon, name, words))| {
            let on = tells_about(about, cx);
            let this = cx.entity();
            let turn = move |on, _: &mut Window, cx: &mut App| {
                tell_about(about, on, cx);
                this.update(cx, |_, cx| cx.notify());
            };
            let pick = switch(("tells", index), if on { "On" } else { "Off" }, on, cx, turn);
            row(icon.size(px(24.)), name, words, vec![pick.into_any_element()], index == 0, cx).into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        let style = cx.style();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_body(&style)
            .text_color(style.colors.text)
            .child(Card::new().flush().children(rows));
        let words = "Choose what this computer notifies you about.";
        page("notifications", "Notifications", words, body, cx)
    }
}
