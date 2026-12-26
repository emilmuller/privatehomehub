//! How much the assistant may do with each mailbox, and whom it may write to without asking.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, HomeAssistant, Loaded, failure, online};
use hub_client::protocol::{
    ai::Permission,
    mail::{MailAccess, Mailbox, SENDS_TO},
};
use hub_ui::{
    ActiveStyle, Button, FormGroup, Icon, Labeled, Notice, Segmented, StyledText, Tone, close_dialog, dialog_content,
    form_block, form_row, motion::Appears, open_dialog, row, smooth,
};
use uuid::Uuid;

use crate::{ENVELOPE, post::Post, signs::one_of_a_few};

/// What each step adds to the one before it.
const ADDS: [(MailAccess, &str); 3] = [
    (MailAccess::Read, "Finds emails and answers questions about them"),
    (MailAccess::Organize, "Sorts, labels and summarizes new emails, creates rules and writes drafts"),
    (MailAccess::Send, "Sends emails and unsubscribes you. Asks first, except for people you always allow"),
];

/// The choice for one mailbox, and what comes with it, as the first row of a [`FormGroup`].
pub fn choice(
    mailbox: Uuid,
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
            let id = SharedString::from(format!("{id}-{index}-{name}"));
            div().absolute().inset_0().child(icon.size(px(16.)).text_color(color)).shown(id, is_shown)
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
    let lines = form_block().pt(px(4.)).flex().flex_col().gap(px(8.)).children(lines.collect::<Vec<_>>());
    div().w_full().child(form_row("Access", pick, cx)).child(lines).into_any_element()
}

/// Whom the assistant may write to without asking, as a row of a [`FormGroup`]. There is nothing to see while that is
/// nobody.
pub struct Allowed {
    people: Loaded<Vec<Permission>>,
}

impl Allowed {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let this = Self { people: Loaded::Loading };
        Self::load(cx);
        this
    }

    fn is_empty(&self) -> bool {
        self.people.ready().is_none_or(Vec::is_empty)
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
        let people = self.people.ready().filter(|people| !people.is_empty());
        let people = people.map(|people| {
            let chips = people.iter().enumerate().map(|(index, one)| {
                let (key, address) = (one.key.clone(), one.key.trim_start_matches(SENDS_TO).to_owned());
                let take = Button::icon_only(("take", index), Icon::Close, format!("Stop allowing {address}"))
                    .on_click(cx.listener(move |this, _, _, cx| this.take(key.clone(), cx)));
                one_of_a_few(address, take, cx)
            });
            let chips = div().flex().flex_wrap().gap(px(6.)).children(chips.collect::<Vec<_>>());
            Labeled::new("Can email without asking", chips).wide()
        });
        smooth("allowed").children(people)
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
        let allowed = cx.new(Allowed::new);
        cx.observe(&allowed, |_, _, cx| cx.notify()).detach();
        Self { post, allowed, trouble: None }
    }

    fn choose(&mut self, id: Uuid, access: MailAccess, cx: &mut Context<Self>) {
        self.trouble = None;
        let saved = self.post.update(cx, |post, cx| post.let_assistant(id, access, cx));
        cx.spawn(async move |this, cx| {
            let Err(error) = saved.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.trouble = Some(failure(&error, cx));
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
            FormGroup::new().title(mailbox.address.clone()).child(choice(id, mailbox.details.access, pick, cx))
        });
        let choices: Vec<_> = choices.collect();
        let has_allowed = can_send && !self.allowed.read(cx).is_empty();
        let allowed = has_allowed.then(|| FormGroup::new().child(self.allowed.clone()));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .children(choices)
            .children(allowed)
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
