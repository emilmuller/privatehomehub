//! What people can choose about a mailbox: how others see them, and how much of it the assistant gets.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Task, Window, div, px};
use hub_accounts_ui::{Enter, Look, PartSettings, add_account, add_account_at, look_at};
use hub_app::{Account, HomeAssistant, Loaded, online};
use hub_client::{
    Error,
    protocol::{
        accounts::{ConnectedAccount, Part, Service},
        mail::{MailAccess, Mailbox, MailboxDetails},
        wiki::Topic,
    },
};
use hub_ui::{Field, FormGroup, LongField, form_words, smooth, switch};
use hub_views::mail;
use uuid::Uuid;

use crate::{
    access::{Allowed, choice},
    automatic::ENOUGH,
};

/// Lets the hub into another mailbox.
pub fn add_mailbox(window: &mut Window, cx: &mut App) {
    add_account(Some(Part::Mail), window, cx);
}

/// The same at the service somebody clicked.
pub fn add_mailbox_at(service: Service, window: &mut Window, cx: &mut App) {
    add_account_at(service, Some(Part::Mail), window, cx);
}

/// Shows the settings of a mailbox, or signs in again if the hub does not get into it any more.
pub fn look_at_mailbox(mailbox: Uuid, window: &mut Window, cx: &mut App) {
    look_at(mailbox, Look::Part(Part::Mail), window, cx);
}

pub struct MailboxSettings {
    mailbox: Loaded<Mailbox>,
    /// Whether the hub has just begun with it. The first questions are only the ones that matter right away.
    is_new: bool,
    name: Entity<InputState>,
    signature: Entity<TextareaState>,
    access: MailAccess,
    loads_pictures: bool,
    syncs_drafts: bool,
    follows_up: bool,
    /// Whether the assistant handles new mail by itself, now and on the hub.
    handles: bool,
    handled: bool,
    allowed: Entity<Allowed>,
}

impl EventEmitter<Enter> for MailboxSettings {}

impl MailboxSettings {
    pub fn new(account: &ConnectedAccount, is_new: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name"));
        cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                cx.emit(Enter);
            }
        })
        .detach();
        let (session, id) = (Account::session(cx), account.id);
        let call = online(cx, async move {
            let handling = session.ai().handling(&Topic::mail_account(id)).await?;
            Ok((session.mailbox(id).await?, handling.is_on))
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok((mailbox, is_handled)) => {
                        (this.handles, this.handled) = (is_handled, is_handled);
                        this.fill_in(mailbox, window, cx);
                    }
                    Err(error) => this.mailbox = Loaded::Failed(hub_app::failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        Self {
            mailbox: Loaded::Loading,
            is_new,
            name,
            signature: cx.new(|cx| TextareaState::new(window, cx).placeholder("Optional")),
            access: MailAccess::default(),
            loads_pictures: true,
            syncs_drafts: true,
            follows_up: true,
            handles: false,
            handled: false,
            allowed: cx.new(Allowed::new),
        }
    }

    fn fill_in(&mut self, mailbox: Mailbox, window: &mut Window, cx: &mut Context<Self>) {
        let details = mailbox.details.clone();
        self.name.update(cx, |state, cx| state.set_value(details.name, window, cx));
        self.signature.update(cx, |state, cx| state.set_value(details.signature, window, cx));
        self.access = details.access;
        self.loads_pictures = details.loads_pictures;
        self.syncs_drafts = details.syncs_drafts;
        self.follows_up = details.follows_up;
        self.mailbox = Loaded::Ready(mailbox);
    }
}

impl PartSettings for MailboxSettings {
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), Error>> {
        let Some(mailbox) = self.mailbox.ready() else { return Task::ready(Ok(())) };
        let details = MailboxDetails {
            name: self.name.read(cx).value().trim().to_owned(),
            signature: self.signature.read(cx).value().trim().to_owned(),
            access: self.access,
            loads_pictures: self.loads_pictures,
            syncs_drafts: self.syncs_drafts,
            follows_up: self.follows_up,
        };
        let is_new = details != mailbox.details;
        let turned = (self.handles != self.handled).then_some(self.handles);
        let (session, id) = (Account::session(cx), mailbox.id);
        online(cx, async move {
            if is_new {
                session.change_mailbox(id, &details).await?;
            }
            if let Some(is_on) = turned {
                session.ai().turn_handling(&Topic::mail_account(id), is_on).await?;
            }
            Ok(())
        })
    }
}

impl Render for MailboxSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, service) = match &self.mailbox {
            Loaded::Ready(mailbox) => (mailbox.id, mail::service(mailbox).to_owned()),
            waiting => return waiting.show(cx, |_| div().into_any_element()),
        };
        let this = cx.weak_entity();
        let pick = move |access, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.access = access;
                this.handles &= access >= ENOUGH;
                cx.notify();
            });
        };
        let access = choice(id, self.access, pick, cx);
        let this = cx.weak_entity();
        let load = switch("pictures", "Load pictures automatically", self.loads_pictures, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.loads_pictures = on;
                cx.notify();
            });
        });
        let this = cx.weak_entity();
        let sync = switch("drafts", "Sync drafts", self.syncs_drafts, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.syncs_drafts = on;
                cx.notify();
            });
        });
        let this = cx.weak_entity();
        let follow = switch("follow-up", "Remind me about missing replies", self.follows_up, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.follows_up = on;
                cx.notify();
            });
        });
        let why = "Your hub gets them when an email arrives, so senders can't see when you read it.";
        let with_why = |switch: AnyElement, why: String| div().w_full().child(switch).child(form_words(why, cx));
        let pictures = with_why(load.into_any_element(), why.to_owned());
        let why = format!(
            "Syncs your drafts with {service}, so you can continue them in other apps. When this is off, your drafts stay on \
             your hub."
        );
        let drafts = with_why(sync.into_any_element(), why);
        let why = "If no one has replied to an email you sent by the next day, the assistant checks whether you asked \
                   for something. If you did, the email comes back to your inbox after a few days.";
        let follow = with_why(follow.into_any_element(), why.to_owned());
        let this = cx.weak_entity();
        let handle = switch("handle", "Handle new emails automatically", self.handles, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.handles = on;
                // It shows right above what this changes.
                this.access = if on { this.access.max(ENOUGH) } else { this.access };
                cx.notify();
            });
        });
        let why = format!(
            "{} reads each new email, does what needs to be done and notifies you only when it matters. Instructions and \
             activity are in Mail under {}.",
            HomeAssistant::begins(cx),
            HomeAssistant::name(cx),
        );
        let handle = with_why(handle.into_any_element(), why);
        // It has to be allowed to look at new mail by itself.
        let follow = (self.access >= MailAccess::Organize).then_some(follow);
        let allowed = (self.access == MailAccess::Send).then(|| self.allowed.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(Field::new(&self.name, "Your name").hint("Shown to recipients."))
                    .when(!self.is_new, |this| this.child(LongField::new(&self.signature, "Signature"))),
            )
            .when(!self.is_new, |this| this.child(FormGroup::new().child(pictures).child(drafts)))
            .child(
                FormGroup::new()
                    .title(HomeAssistant::name(cx))
                    .child(access)
                    .child(handle)
                    .child(smooth("follow-ups").children(follow))
                    .child(smooth("allowed-people").children(allowed)),
            )
            .into_any_element()
    }
}
