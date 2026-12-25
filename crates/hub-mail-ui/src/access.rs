//! How much the assistant may do with each mailbox, and whom it may write to without asking.

use gpui_kit::prelude::*;
use gpui_kit::{AnimationExt, AnyElement, App, Context, Entity, SharedString, SpringAnimation, Window, div, px};
use hub_app::{Account, HomeAssistant, Loaded, failure, online};
use hub_client::protocol::{
    ai::Permission,
    mail::{MailAccess, Mailbox, MailboxDetails, SENDS_TO},
};
use hub_ui::{
    ActiveStyle, Button, Icon, Notice, Segmented, StyledText, Tone, close_dialog, dialog_content, motion::GLIDE,
    open_dialog, row, smooth,
};
use uuid::Uuid;

use crate::{ENVELOPE, post::Post};

/// What each step adds to the one before it.
const ADDS: [(MailAccess, &str); 3] = [
    (MailAccess::Read, "Finds emails and answers questions about them"),
    (MailAccess::Organize, "Sorts, labels and summarizes new emails, creates rules and writes drafts"),
    (MailAccess::Send, "Sends emails and unsubscribes you. Asks first, except for people you always allow"),
];

/// The choice for one mailbox, and what comes with it. `title` is what stands beside the choice.
pub fn choice(
    mailbox: Uuid,
    title: impl Into<SharedString>,
    now: MailAccess,
    on_pick: impl Fn(MailAccess, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let id = SharedString::from(format!("access-{mailbox}"));
    let names = MailAccess::ALL.iter().map(|access| access.name().into()).collect();
    let selected = MailAccess::ALL.iter().position(|access| *access == now).unwrap_or(0);
    let pick = Segmented::of(id.clone(), names, selected, move |index, window, cx| {
        on_pick(MailAccess::ALL[index], window, cx);
    });
    let lines = ADDS.iter().enumerate().map(|(index, (needs, words))| {
        let may = now >= *needs;
        let sign = |icon: Icon, name: &'static str, is_shown: bool| {
            let color = if is_shown && may { c.accent_text } else { c.text_disabled };
            let light = SpringAnimation::new(GLIDE).to(if is_shown { 1.0_f32 } else { 0. });
            let id = SharedString::from(format!("{id}-{index}-{name}"));
            div()
                .absolute()
                .inset_0()
                .child(icon.size(px(16.)).text_color(color))
                .with_spring(id, light, |this, t| this.opacity(t.clamp(0., 1.)))
        };
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div().relative().flex_none().size(px(16.)).mt(px(1.)).child(sign(Icon::Check, "may", may)).child(sign(
                    Icon::Named("minus"),
                    "may-not",
                    !may,
                )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_caption(&style)
                    .text_color(if may { c.text } else { c.text_disabled })
                    .child(*words),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .p(px(14.))
        .rounded(style.metrics.card_radius)
        .bg(c.card)
        .border_1()
        .border_color(c.card_border)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(title.into()))
                .child(pick),
        )
        .child(div().flex().flex_col().gap(px(8.)).children(lines.collect::<Vec<_>>()))
        .into_any_element()
}

/// Whom the assistant may write to without asking. There is nothing to see while that is nobody.
pub struct Allowed {
    people: Loaded<Vec<Permission>>,
}

impl Allowed {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let this = Self { people: Loaded::Loading };
        Self::load(cx);
        this
    }

    fn load(cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.people, async move {
            let mut all = ai.permissions().await?;
            all.retain(|one| one.key.starts_with(SENDS_TO));
            Ok(all)
        });
    }

    fn take(&mut self, key: String, cx: &mut Context<Self>) {
        // It goes at once. If the hub could not do it, it comes back.
        if let Some(people) = self.people.ready_mut() {
            people.retain(|one| one.key != key);
        }
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.take_permission(&key).await });
        cx.spawn(async move |this, cx| {
            let _ = answer.await;
            this.update(cx, |_, cx| Self::load(cx))
        })
        .detach();
        cx.notify();
    }
}

impl Render for Allowed {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let people = self.people.ready().filter(|people| !people.is_empty());
        let chips = people.map(|people| {
            let chips = people.iter().enumerate().map(|(index, one)| {
                let (key, address) = (one.key.clone(), one.key.trim_start_matches(SENDS_TO).to_owned());
                let take = Button::icon_only(("take", index), Icon::Close, format!("Stop allowing {address}"))
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| this.take(key.clone(), cx)));
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .rounded_full()
                    .bg(c.control)
                    .border_1()
                    .border_color(c.control_border)
                    .text_caption(&style)
                    .text_color(c.text)
                    .child(address)
                    .child(take)
            });
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_caption(&style).child("Can email without asking"))
                .child(div().flex().flex_wrap().gap(px(6.)).children(chips.collect::<Vec<_>>()))
        });
        smooth("allowed").children(chips)
    }
}

/// Every mailbox with its choice. It counts right away, without a button to save it.
pub struct AllAccess {
    post: Entity<Post>,
    allowed: Entity<Allowed>,
    trouble: Option<SharedString>,
}

impl AllAccess {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        Self { post, allowed: cx.new(Allowed::new), trouble: None }
    }

    fn choose(&mut self, id: Uuid, access: MailAccess, cx: &mut Context<Self>) {
        self.trouble = None;
        let details = self.post.update(cx, |post, cx| {
            let mailbox = post.mailboxes.ready_mut()?.iter_mut().find(|mailbox| mailbox.id == id)?;
            mailbox.details.access = access;
            cx.notify();
            Some(MailboxDetails { access, ..mailbox.details.clone() })
        });
        let Some(details) = details else { return };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.change_mailbox(id, &details).await });
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.trouble = Some(failure(&error, cx));
                this.post.update(cx, |_, cx| Post::load_mailboxes(cx));
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AllAccess {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mailboxes: Vec<Mailbox> = self.post.read(cx).mailboxes.ready().cloned().unwrap_or_default();
        let can_send = mailboxes.iter().any(|mailbox| mailbox.details.access == MailAccess::Send);
        let choices = mailboxes.iter().map(|mailbox| {
            let (id, this) = (mailbox.id, cx.weak_entity());
            let pick = move |access, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.choose(id, access, cx));
            };
            choice(id, mailbox.address.clone(), mailbox.details.access, pick, cx)
        });
        let choices: Vec<_> = choices.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(choices)
            .children(can_send.then(|| self.allowed.clone()))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
    }
}

/// The same in a dialog.
struct AccessDialog(Entity<AllAccess>);

impl Render for AccessDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(dialog_content(self.0.clone(), window, cx))
            .child(div().flex().justify_end().child(done))
    }
}

/// What the page about the assistant's autonomy says about mail.
pub struct AccessRow {
    post: Entity<Post>,
}

impl AccessRow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        Self { post }
    }
}

impl Render for AccessRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mailboxes = self.post.read(cx).mailboxes.ready().filter(|mailboxes| !mailboxes.is_empty());
        let row = mailboxes.map(|mailboxes| {
            let each = mailboxes.iter().map(|one| format!("{}: {}", one.address, one.details.access.name()));
            let icon = ENVELOPE.size(px(20.)).text_color(cx.style().colors.accent_text);
            let title = if mailboxes.len() > 1 { "Email accounts" } else { "Email account" };
            let change = Button::new("access", "Change").on_click(|_, window, cx| {
                let title = format!("{}'s access to email", HomeAssistant::begins(cx));
                open_dialog(
                    title,
                    px(500.),
                    |_, cx| {
                        let all = cx.new(AllAccess::new);
                        cx.new(|_| AccessDialog(all))
                    },
                    window,
                    cx,
                );
            });
            row(icon, title, each.collect::<Vec<_>>().join(", "), vec![change.into_any_element()], false, cx)
        });
        div().children(row)
    }
}
