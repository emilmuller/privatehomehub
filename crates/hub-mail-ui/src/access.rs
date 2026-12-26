//! Whether the assistant gets to see a mailbox, and how much it does there by itself.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, SharedString, Window, div, px};
use hub_chat_ui::levels::{Levels, choice};
use hub_client::protocol::mail::Mailbox;
use hub_ui::{ActiveStyle, AssistantIcon, Button, Icon, on_off, row, row_within};
use hub_views::autonomy::{Level, about_mail};
use uuid::Uuid;

use crate::post::Post;

/// What people read about it, wherever they choose it.
pub const ACCESS: &str = "Assistant access";
pub const AUTONOMY: &str = "Autonomy";

pub fn about_access(can_read: bool) -> &'static str {
    match can_read {
        true => {
            "The assistant can read this mailbox. No one else at home can see your email, not even through the assistant"
        }
        false => "The assistant can't read this mailbox, not even when you ask",
    }
}

/// The menu with the levels for a mailbox, which counts right away.
fn levels_of(mailbox: &Mailbox, level: Level, levels: &Entity<Levels>) -> AnyElement {
    let (levels, topic) = (levels.downgrade(), mailbox.topic());
    let id = SharedString::from(format!("level-{}", mailbox.id));
    let steps = level.steps("Personal", |level| about_mail(level).into());
    choice(id, steps, level.own, move |level, _, cx| {
        let _ = levels.update(cx, |levels, cx| levels.choose(topic.clone(), level, cx));
    })
    .into_any_element()
}

/// Both for one mailbox, above what the assistant did there.
pub struct MailboxAccess {
    mailbox: Uuid,
    post: Entity<Post>,
    levels: Entity<Levels>,
}

impl MailboxAccess {
    pub fn new(mailbox: Uuid, cx: &mut Context<Self>) -> Self {
        let (post, levels) = (Post::of(cx), Levels::of(cx));
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        cx.observe(&levels, |_, _, cx| cx.notify()).detach();
        Self { mailbox, post, levels }
    }
}

impl Render for MailboxAccess {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(mailbox) = self.post.read(cx).mailbox(self.mailbox).cloned() else { return div() };
        let can_read = mailbox.details.assistant;
        let (post, id) = (self.post.downgrade(), mailbox.id);
        let turn = on_off("access", ACCESS, can_read, cx, move |is_in, _, cx| {
            let _ = post.update(cx, |post, cx| post.let_assistant(id, is_in, cx));
        });
        let eye = Icon::Eye.size(px(20.)).text_color(cx.style().colors.accent_text);
        let access = row(eye, ACCESS, about_access(can_read), vec![turn.into_any_element()], true, cx);
        let level = self.levels.read(cx).at(&mailbox.topic()).filter(|_| can_read).map(|level| {
            let front = AssistantIcon::new("level", px(20.));
            let menu = levels_of(&mailbox, level, &self.levels);
            row(front, AUTONOMY, about_mail(level.now()), vec![menu], false, cx)
        });
        div().child(access).children(level)
    }
}

/// What the page about the assistant's autonomy says about mail: a line for each mailbox.
pub struct Mailboxes {
    post: Entity<Post>,
    levels: Entity<Levels>,
}

impl Mailboxes {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (post, levels) = (Post::of(cx), Levels::of(cx));
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        cx.observe(&levels, |_, _, cx| cx.notify()).detach();
        Self { post, levels }
    }
}

impl Render for Mailboxes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mailboxes: Vec<Mailbox> = self.post.read(cx).mailboxes.ready().cloned().unwrap_or_default();
        let has_many = mailboxes.len() > 1;
        let line = |mailbox: &Mailbox| {
            let name = if has_many { format!("Email, {}", mailbox.address) } else { "Email".to_owned() };
            if !mailbox.details.assistant {
                let (post, id) = (self.post.downgrade(), mailbox.id);
                let allow = SharedString::from(format!("allow-{id}"));
                let allow = Button::new(allow, "Allow access").on_click(move |_, _, cx| {
                    let _ = post.update(cx, |post, cx| post.let_assistant(id, true, cx));
                });
                let words = Some(about_access(false).into());
                return Some(row_within(name, words, vec![allow.into_any_element()], cx));
            }
            let level = self.levels.read(cx).at(&mailbox.topic())?;
            Some(row_within(name, None, vec![levels_of(mailbox, level, &self.levels)], cx))
        };
        let lines: Vec<_> = mailboxes.iter().filter_map(line).collect();
        div().children(lines)
    }
}
